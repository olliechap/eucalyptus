//! VEH-09: a vehicle's fidelity follows its distance, and nobody sees it change.

use euc_asset_db::AssetId;
use euc_diagnostics::{MetricRegistry, Metrics};
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, RigidBody, ShapeRef, SimJobs,
    Velocity, WorldTransform,
};
use euc_vehicles::{
    chassis_body, examples, spawn_vehicle, Fidelity, GearRequest, KinematicPath, Vehicle,
    VehicleDesc, VehicleError, VehicleFocus, VehicleInput, VehicleLod, VehicleLodStats,
    VehicleModel, VehicleModels, VehicleSettings, VehicleSpawn, VehiclesPlugin, Wheels,
    VEHICLE_METRICS,
};

const CAR: AssetId = AssetId(1);
const CART: AssetId = AssetId(2);
const BIKE: AssetId = AssetId(3);
const HATCHBACK: AssetId = AssetId(4);
const SPORTS_CAR: AssetId = AssetId(5);
const SUV: AssetId = AssetId(6);
const TRUCK: AssetId = AssetId(7);
const BICYCLE: AssetId = AssetId(8);
const DT: f32 = 1.0 / 60.0;

fn world_of(workers: usize) -> World {
    world_at(workers, 60)
}

fn world_at(workers: usize, rate: u32) -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(workers));
    PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: rate,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    for (id, desc) in [
        (CAR, examples::car()),
        (CART, examples::gravity_cart()),
        (BIKE, examples::motorbike()),
        (HATCHBACK, examples::hatchback()),
        (SPORTS_CAR, examples::sports_car()),
        (SUV, examples::suv()),
        (TRUCK, examples::truck()),
        (BICYCLE, examples::bicycle()),
    ] {
        models.insert(id, VehicleModel::new(desc.unwrap()).unwrap());
    }
    world
}

fn desc(world: &World, id: AssetId) -> VehicleDesc {
    let models = world.resource::<VehicleModels>().unwrap();
    VehicleDesc::clone(models.get(id).unwrap().desc())
}

fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// A square of ground whose top goes through the origin.
fn ground(world: &mut World, tilt: Quat, half: f32) -> Entity {
    let entity = world.spawn();
    let place = WorldTransform {
        position: WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::Y)),
        rotation: tilt,
    };
    world.insert(entity, place).unwrap();
    let shape = ShapeRef::cuboid(Vec3::new(half, 1.0, half));
    world.insert(entity, Collider::new(shape)).unwrap();
    entity
}

/// The height of the origin over level ground, a little down on its springs.
fn ride_height(desc: &VehicleDesc) -> f32 {
    let axle = &desc.axles[0];
    let suspension = &axle.wheel.suspension;
    let load = desc.chassis.mass_kg * 9.81 / desc.wheel_count() as f32;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

fn pose(world: &World, vehicle: Entity) -> WorldTransform {
    *world.get::<WorldTransform>(vehicle).unwrap()
}

fn velocity(world: &World, vehicle: Entity) -> Velocity {
    world.get::<Velocity>(vehicle).copied().unwrap_or_default()
}

fn fidelity(world: &World, vehicle: Entity) -> Fidelity {
    world.get::<Vehicle>(vehicle).unwrap().fidelity
}

/// Looks at the world from so far above the origin that a vehicle near it runs at `fidelity`.
fn look(world: &mut World, from: WorldPos, fidelity: Fidelity) {
    let up = match fidelity {
        Fidelity::Full => 10.0,
        Fidelity::Reduced => 250.0,
        Fidelity::Kinematic => 600.0,
    };
    let focus = world.resource_mut::<VehicleFocus>().unwrap();
    focus.0.clear();
    focus.0.push(from.offset(Vec3::new(0.0, up, 0.0)));
}

/// A vehicle standing on level ground at (`x`, `z`), its fidelity handed over.
fn stand(world: &mut World, model: AssetId, x: f32, z: f32) -> Entity {
    let y = ride_height(&desc(world, model));
    let vehicle = spawn_vehicle(world, &VehicleSpawn::at(model, at(x, y, z))).unwrap();
    world.insert(vehicle, VehicleLod::default()).unwrap();
    vehicle
}

/// A winding lap of a tilted square, driven for ever by something like a driver.
struct Lap {
    world: World,
    vehicle: Entity,
    tilt: Quat,
    /// The next of the lap's points to add.
    next: usize,
    speed: f32,
}

/// Less than half a metre apart: a vehicle turns at once where its path does.
const LAP_POINTS: usize = 1440;

impl Lap {
    fn point(tilt: Quat, index: usize) -> WorldPos {
        let turn = std::f32::consts::TAU * (index % LAP_POINTS) as f32 / LAP_POINTS as f32;
        let radius = 100.0 + 8.0 * (5.0 * turn).sin();
        let flat = Vec3::new(radius * turn.cos(), 0.0, radius * turn.sin());
        WorldPos::ORIGIN.offset(tilt.rotate(flat))
    }

    fn new(model: AssetId, speed: f32, workers: usize) -> Self {
        let mut world = world_of(workers);
        // 6 in 100, so that a lap climbs, falls and leans to either side.
        let tilt = Quat::from_axis_angle(Vec3::X, 0.06);
        ground(&mut world, tilt, 150.0);
        let points: Vec<WorldPos> = (0..480).map(|i| Self::point(tilt, i)).collect();
        let path = KinematicPath::new(&points, speed)
            .unwrap()
            .starting_at(20.0);
        let spawn = VehicleSpawn {
            fidelity: Fidelity::Kinematic,
            ..VehicleSpawn::at(model, WorldPos::ORIGIN)
        };
        let vehicle = spawn_vehicle(&mut world, &spawn).unwrap();
        world.insert(vehicle, path).unwrap();
        world.insert(vehicle, VehicleLod::default()).unwrap();
        let mut lap = Self {
            world,
            vehicle,
            tilt,
            next: 480,
            speed,
        };
        // One spawned far from its path is put on it.
        for _ in 0..10 {
            lap.tick(Fidelity::Kinematic);
        }
        lap
    }

    fn drive(&mut self) {
        let here = pose(&self.world, self.vehicle);
        let to_local = here.rotation.inverse();
        let velocity = velocity(&self.world, self.vehicle);
        let speed = -to_local.rotate(velocity.linear).z;
        // Along the lap: what is 8 m ahead of the nearest point.
        let near = (0..LAP_POINTS)
            .min_by(|a, b| {
                let off = |i: &usize| Self::point(self.tilt, *i).distance(here.position);
                off(a).total_cmp(&off(b))
            })
            .unwrap();
        let aim = Self::point(self.tilt, near + 24).relative_to(here.position);
        let aim = to_local.rotate(aim);
        // By hand: the bend through the aim, over a wheelbase of about 2.6 m, or the lorry's.
        let bend = 2.0 * aim.x / aim.dot(aim);
        let model = self.model();
        let locks = desc(&self.world, model).axles[0].max_steer_rad;
        let input = self.world.get_mut::<VehicleInput>(self.vehicle).unwrap();
        let base = if model == TRUCK { 5.2 } else { 2.6 };
        input.steer = ((base * bend).atan() / locks).clamp(-1.0, 1.0);
        if model == BIKE || model == BICYCLE {
            // A rider's hands ask for a lean: full steer is about 1 g.
            input.steer = (speed * speed * bend / 9.81).clamp(-1.0, 1.0);
        }
        let short = self.speed - speed;
        input.throttle = (0.15 + 0.3 * short).clamp(0.0, 1.0);
        input.brake = (-0.2 * short - 0.1).clamp(0.0, 1.0);
        // The cart has no engine: a hand pushes it.
        if self.model() == CART
            && let Ok(body) = chassis_body(&self.world, self.vehicle)
        {
            let com = vec3(desc(&self.world, CART).chassis.com_offset);
            let at = here.position.offset(here.rotation.rotate(com));
            let push = short.clamp(-2.0, 2.0) * DT * desc(&self.world, CART).chassis.mass_kg;
            let physics = self.world.resource_mut::<PhysicsWorld>().unwrap();
            physics
                .apply_impulse(body, here.rotation.rotate(-Vec3::Z) * push, at)
                .unwrap();
        }
    }

    fn model(&self) -> AssetId {
        self.world.get::<Vehicle>(self.vehicle).unwrap().model
    }

    fn tick(&mut self, wanted: Fidelity) {
        let from = pose(&self.world, self.vehicle).position;
        look(&mut self.world, from, wanted);
        // Traffic lays the path a third of a lap ahead of wherever the vehicle is.
        let near = (0..LAP_POINTS)
            .min_by(|a, b| {
                let off = |i: &usize| Self::point(self.tilt, *i).distance(from);
                off(a).total_cmp(&off(b))
            })
            .unwrap();
        let ahead = (self.next + LAP_POINTS - near) % LAP_POINTS;
        let path = self.world.get_mut::<KinematicPath>(self.vehicle).unwrap();
        if ahead < 320 || path.left_m() < 30.0 {
            for _ in 0..160 {
                path.extend(&[Self::point(self.tilt, self.next)]).unwrap();
                self.next += 1;
            }
        }
        path.drop_passed(10.0);
        self.drive();
        self.world.run_schedule();
    }

    /// The chassis' centre of mass and its velocity.
    fn motion(&self) -> (WorldPos, Vec3) {
        let at = pose(&self.world, self.vehicle);
        let com = vec3(desc(&self.world, self.model()).chassis.com_offset);
        (
            at.position.offset(at.rotation.rotate(com)),
            velocity(&self.world, self.vehicle).linear,
        )
    }
}

/// The gate: 500 changes over every pair of fidelities on a lap with bends, a grade and a lean.
#[test]
fn nobody_sees_the_fidelity_change() {
    use Fidelity::{Full, Kinematic, Reduced};
    // Every ordered pair once.
    let round = [Reduced, Full, Kinematic, Reduced, Kinematic, Full];
    for (model, speed) in [
        (CAR, 14.0),
        (CART, 6.0),
        (BIKE, 14.0),
        (HATCHBACK, 14.0),
        (SPORTS_CAR, 14.0),
        (SUV, 14.0),
        (TRUCK, 11.0),
        (BICYCLE, 8.0),
    ] {
        let mut lap = Lap::new(model, speed, 0);
        let mut seen = std::collections::BTreeMap::new();
        let mut changes = 0;
        let (mut farthest, mut hardest) = (0.0f32, 0.0f32);
        let mut turn = 0;
        while changes < 250 {
            let wanted = round[turn % round.len()];
            turn += 1;
            let mut since = 0;
            // Until it is there, and then for a while of no fixed length.
            for wait in 0.. {
                let had = fidelity(&lap.world, lap.vehicle);
                let (from, v) = lap.motion();
                lap.tick(wanted);
                let has = fidelity(&lap.world, lap.vehicle);
                if has != had {
                    let (to, w) = lap.motion();
                    let jump = to.relative_to(from.offset(v * DT)).length();
                    farthest = farthest.max(jump);
                    hardest = hardest.max((w - v).length());
                    assert!(
                        jump < 0.02 && (w - v).length() < 0.2,
                        "{model:?} {had:?} to {has:?} in tick {wait} of {turn}: {jump} m, {v:?} to {w:?}"
                    );
                    *seen.entry((had, has)).or_insert(0) += 1;
                    changes += 1;
                }
                if has == wanted {
                    since += 1;
                }
                if since > 25 + turn % 7 {
                    break;
                }
                assert!(wait < 1200, "{wanted:?} never came: {:?}", lap.motion());
            }
        }
        println!("{model:?}: {seen:?}; at most {farthest} m and {hardest} m/s");
        assert_eq!(seen.len(), 6);
    }
}

/// After it gets a body on level road, a vehicle neither drops nor rises.
#[test]
fn a_promoted_vehicle_rides_level() {
    for (model, wanted) in [CAR, CART, BIKE]
        .into_iter()
        .flat_map(|model| [(model, Fidelity::Full), (model, Fidelity::Reduced)])
    {
        let mut world = world_of(0);
        ground(&mut world, Quat::IDENTITY, 400.0);
        let path = KinematicPath::new(&[at(0.0, 0.0, 300.0), at(0.0, 0.0, -300.0)], 20.0).unwrap();
        let spawn = VehicleSpawn {
            fidelity: Fidelity::Kinematic,
            ..VehicleSpawn::at(model, at(0.0, 0.0, 300.0))
        };
        let vehicle = spawn_vehicle(&mut world, &spawn).unwrap();
        world.insert(vehicle, path).unwrap();
        world.insert(vehicle, VehicleLod::default()).unwrap();
        for _ in 0..30 {
            world.run_schedule();
        }
        let height = pose(&world, vehicle).position.0.y;
        let from = pose(&world, vehicle).position;
        look(&mut world, from, wanted);
        let mut most = 0.0f64;
        let mut ticks = 0;
        while ticks < 60 {
            world.run_schedule();
            ticks += i32::from(fidelity(&world, vehicle) == wanted);
            most = most.max((pose(&world, vehicle).position.0.y - height).abs());
        }
        println!("{model:?} {wanted:?}: {most} m");
        assert!(most < 0.02, "{model:?} {wanted:?}: {most} m");
        let wheels = world.get::<Wheels>(vehicle).unwrap();
        let wheels_of = desc(&world, model).wheel_count();
        assert_eq!(wheels.grounded(), wheels_of);
        if model != CART {
            let train = wheels.drivetrain();
            assert!(train.gear > 1 && train.engine_rpm() > 1000.0, "{train:?}");
        }
    }
}

/// The gate: parked on 20 degrees and switched to and fro, a car does not walk down.
#[test]
fn a_parked_car_does_not_slip_when_its_fidelity_changes() {
    let mut world = world_of(0);
    let tilt = Quat::from_axis_angle(Vec3::new(-1.0, 0.0, -0.5), 20.0f32.to_radians());
    ground(&mut world, tilt, 10.0);
    let up = tilt.rotate(Vec3::Y) * ride_height(&desc(&world, CAR));
    let spawn = VehicleSpawn {
        rotation: tilt,
        ..VehicleSpawn::at(CAR, WorldPos::ORIGIN.offset(up))
    };
    let car = spawn_vehicle(&mut world, &spawn).unwrap();
    world.get_mut::<VehicleInput>(car).unwrap().brake = 1.0;
    for _ in 0..180 {
        world.run_schedule();
    }
    let from = pose(&world, car).position;
    let mut most = 0.0f32;
    for change in 0..100 {
        let to = [Fidelity::Reduced, Fidelity::Full][change % 2];
        world.get_mut::<Vehicle>(car).unwrap().fidelity = to;
        for _ in 0..30 + change % 3 {
            world.run_schedule();
            most = most.max(pose(&world, car).position.relative_to(from).length());
        }
    }
    println!("at most {} mm", 1e3 * most);
    assert!(most < 0.01, "{most}");
}

/// A parked car far away needs no path to give its body up, and stands where it stood when it gets
/// one again.
#[test]
fn a_parked_car_gives_its_body_up_without_a_path() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 50.0);
    let car = stand(&mut world, CAR, 0.0, 0.0);
    world.get_mut::<VehicleInput>(car).unwrap().brake = 1.0;
    look(&mut world, WorldPos::ORIGIN, Fidelity::Kinematic);
    world.run_schedule();
    assert_eq!(fidelity(&world, car), Fidelity::Reduced, "not yet still");
    for _ in 0..240 {
        world.run_schedule();
    }
    assert_eq!(fidelity(&world, car), Fidelity::Kinematic);
    assert!(chassis_body(&world, car).is_err());
    let parked = pose(&world, car);
    look(&mut world, WorldPos::ORIGIN, Fidelity::Full);
    for _ in 0..60 {
        world.run_schedule();
    }
    assert_eq!(fidelity(&world, car), Fidelity::Full);
    let off = pose(&world, car).position.relative_to(parked.position);
    assert!(off.length() < 2e-3, "{off:?}");
}

#[test]
fn a_vehicle_that_is_off_its_path_or_on_its_side_keeps_its_body() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 100.0);
    look(&mut world, WorldPos::ORIGIN, Fidelity::Kinematic);
    let beside = |x: f32| KinematicPath::new(&[at(x, 0.0, 50.0), at(x, 0.0, -50.0)], 5.0).unwrap();
    let near = stand(&mut world, CAR, 0.0, 0.0);
    world.insert(near, beside(2.5)).unwrap();
    let far = stand(&mut world, CAR, -20.0, 0.0);
    world.insert(far, beside(-16.5)).unwrap();
    // Along a path that goes the other way.
    let against = stand(&mut world, CAR, 20.0, 0.0);
    let back = KinematicPath::new(&[at(20.0, 0.0, -50.0), at(20.0, 0.0, 50.0)], 5.0).unwrap();
    world.insert(against, back).unwrap();
    let on_its_side = stand(&mut world, CAR, 40.0, 0.0);
    world.insert(on_its_side, beside(40.0)).unwrap();
    let side = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2);
    world
        .get_mut::<WorldTransform>(on_its_side)
        .unwrap()
        .rotation = side;
    for _ in 0..120 {
        world.run_schedule();
    }
    assert_eq!(fidelity(&world, near), Fidelity::Kinematic);
    for held in [far, against, on_its_side] {
        assert_eq!(fidelity(&world, held), Fidelity::Reduced);
        assert!(chassis_body(&world, held).is_ok());
    }
    let stats = *world.resource::<VehicleLodStats>().unwrap();
    assert_eq!((stats.kinematic, stats.reduced, stats.waiting), (1, 3, 3));
}

/// No body is made over a hole in the ground or inside another.
#[test]
fn a_vehicle_waits_for_ground_and_for_room() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 50.0);
    let far = |world: &mut World, x: f32| {
        let y = ride_height(&desc(world, CAR));
        let spawn = VehicleSpawn {
            fidelity: Fidelity::Kinematic,
            ..VehicleSpawn::at(CAR, at(x, y, 0.0))
        };
        let car = spawn_vehicle(world, &spawn).unwrap();
        world.insert(car, VehicleLod::default()).unwrap();
        car
    };
    let (over_nothing, blocked, free) = (
        far(&mut world, 55.0),
        far(&mut world, 0.0),
        far(&mut world, 20.0),
    );
    let block = world.spawn();
    world
        .insert(block, WorldTransform::at(at(0.0, 0.5, 0.0)))
        .unwrap();
    world
        .insert(
            block,
            Collider::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))),
        )
        .unwrap();
    world.insert(block, RigidBody::dynamic()).unwrap();
    // The ground is in the snapshot from the first tick on.
    world.run_schedule();
    look(&mut world, WorldPos::ORIGIN, Fidelity::Full);
    for _ in 0..180 {
        world.run_schedule();
    }
    assert_eq!(fidelity(&world, free), Fidelity::Full);
    assert_eq!(fidelity(&world, over_nothing), Fidelity::Kinematic);
    assert_eq!(fidelity(&world, blocked), Fidelity::Kinematic);
    assert_eq!(world.resource::<VehicleLodStats>().unwrap().waiting, 2);
    world.despawn(block).unwrap();
    for _ in 0..180 {
        world.run_schedule();
    }
    assert_eq!(fidelity(&world, blocked), Fidelity::Full);
}

fn settings(world: &mut World) -> &mut VehicleSettings {
    world.resource_mut::<VehicleSettings>().unwrap()
}

/// The nearest get what a cap allows, and keep it until another is nearer by the slack.
#[test]
fn caps_keep_the_nearest_and_do_not_flicker() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 100.0);
    settings(&mut world).max_full = 2;
    settings(&mut world).max_reduced = 1;
    let cars: Vec<Entity> = (0..4)
        .map(|i| stand(&mut world, CAR, 0.0, -12.0 * i as f32))
        .collect();
    // The third is a player's: it counts and keeps its fidelity.
    world.remove::<VehicleLod>(cars[2]).unwrap();
    let all = |world: &World| cars.iter().map(|c| fidelity(world, *c)).collect::<Vec<_>>();
    let focus = |world: &mut World, z: f32| {
        world.resource_mut::<VehicleFocus>().unwrap().0 = vec![at(0.0, 0.0, z)];
        world.run_schedule();
    };
    use Fidelity::{Full, Reduced};
    focus(&mut world, 0.0);
    // The last has no path to follow and has not stood long: past the cap.
    assert_eq!(all(&world), [Full, Reduced, Full, Reduced]);
    let stats = *world.resource::<VehicleLodStats>().unwrap();
    assert_eq!((stats.over_full, stats.over_reduced), (0, 1));
    // Halfway between the first two and a little on: the first keeps its place.
    for z in [-6.5, -5.5, -6.5, -10.0] {
        focus(&mut world, z);
        assert_eq!(all(&world)[..2], [Full, Reduced], "{z}");
    }
    focus(&mut world, -14.0);
    assert_eq!(all(&world)[..2], [Reduced, Full]);
    focus(&mut world, -6.0);
    assert_eq!(all(&world)[..2], [Reduced, Full]);
    // Without anyone to look, nothing changes.
    world.resource_mut::<VehicleFocus>().unwrap().0.clear();
    settings(&mut world).max_full = 0;
    world.run_schedule();
    assert_eq!(all(&world)[..2], [Reduced, Full]);
}

/// Equally far, the one that was spawned first goes first, and no tick makes more than it may.
#[test]
fn ties_and_the_most_changes_in_a_tick() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 100.0);
    settings(&mut world).max_full = 3;
    settings(&mut world).max_lod_changes_per_tick = 2;
    // On a circle about where it is looked at from.
    let mut cars = Vec::new();
    for (x, z) in [(20.0, 0.0), (-20.0, 0.0), (0.0, 20.0), (0.0, -20.0)] {
        let car = stand(&mut world, CAR, x, z);
        world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Kinematic;
        cars.push(car);
    }
    let y = ride_height(&desc(&world, CAR));
    world.run_schedule();
    world.resource_mut::<VehicleFocus>().unwrap().0 = vec![at(0.0, y, 0.0)];
    let mut bodies = 0;
    for _ in 0..200 {
        world.run_schedule();
        let stats = *world.resource::<VehicleLodStats>().unwrap();
        assert!(stats.changes <= 2);
        bodies += stats.changes;
    }
    assert_eq!(bodies, 4);
    let has: Vec<Fidelity> = cars.iter().map(|c| fidelity(&world, *c)).collect();
    use Fidelity::{Full, Reduced};
    assert_eq!(has, [Full, Full, Full, Reduced]);
}

/// How often each vehicle steps: its wheels change only then.
#[test]
fn reduced_vehicles_step_every_second_tick_in_two_halves() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 100.0);
    let mut cars = Vec::new();
    for i in 0..9 {
        let car = stand(&mut world, CAR, 8.0 * i as f32 - 32.0, 0.0);
        world.get_mut::<VehicleInput>(car).unwrap().throttle = 0.3;
        cars.push(car);
        // They come one by one, as traffic does.
        look(&mut world, WorldPos::ORIGIN, Fidelity::Reduced);
        for _ in 0..=i % 3 {
            world.run_schedule();
        }
    }
    for _ in 0..120 {
        world.run_schedule();
    }
    for _ in 0..10 {
        let before: Vec<Wheels> = cars.iter().map(|c| *world.get(*c).unwrap()).collect();
        world.run_schedule();
        let stepped = |i: usize| *world.get::<Wheels>(cars[i]).unwrap() != before[i];
        let count = (0..9).filter(|i| stepped(*i)).count();
        assert!((4..=5).contains(&count), "{count} of 9 stepped");
    }
}

/// A gear asked for between two steps is not lost, and a held body gets its other half later.
#[test]
fn what_comes_between_two_steps_is_kept() {
    let mut desc = examples::car().unwrap();
    desc.gearbox.as_mut().unwrap().automatic = false;
    for tick_of_two in 0..2 {
        let mut world = world_of(0);
        let model = VehicleModel::new(desc.clone()).unwrap();
        world
            .resource_mut::<VehicleModels>()
            .unwrap()
            .insert(CAR, model);
        ground(&mut world, Quat::IDENTITY, 100.0);
        let car = stand(&mut world, CAR, 0.0, 0.0);
        look(&mut world, WorldPos::ORIGIN, Fidelity::Reduced);
        for _ in 0..60 + tick_of_two {
            world.run_schedule();
        }
        assert_eq!(steps_in(&mut world, car, 2), 1, "it steps every other tick");
        world.get_mut::<VehicleInput>(car).unwrap().gear_request = GearRequest::Set(1);
        world.run_schedule();
        world.get_mut::<VehicleInput>(car).unwrap().gear_request = GearRequest::None;
        for _ in 0..2 {
            world.run_schedule();
        }
        let gear = world.get::<Wheels>(car).unwrap().drivetrain().gear;
        assert_eq!(gear, 1, "asked for on tick {tick_of_two} of two");

        let height = pose(&world, car).position.0.y;
        let body = chassis_body(&world, car).unwrap();
        world
            .resource_mut::<PhysicsWorld>()
            .unwrap()
            .hold_body(body);
        for _ in 0..30 {
            world.run_schedule();
            let off = (pose(&world, car).position.0.y - height).abs();
            assert!(off < 2e-3, "{off}");
        }
    }
}

/// Put back at any tick, whatever a change of fidelity was in the middle of, a drive repeats. It
/// does with any number of workers too.
#[test]
fn a_restored_change_repeats_its_ticks() {
    use Fidelity::{Full, Kinematic, Reduced};
    let plan = |tick: usize| [Reduced, Kinematic, Full, Kinematic, Reduced][tick / 90 % 5];
    let state = |lap: &Lap| {
        let physics = lap.world.resource::<PhysicsWorld>().unwrap().state_hash();
        (physics, lap.world.state_hash().unwrap())
    };
    let mut first = Lap::new(CAR, 14.0, 0);
    let mut saved = Vec::new();
    let mut states = Vec::new();
    for tick in 0..450 {
        if tick % 7 == 0 {
            let physics = first.world.resource::<PhysicsWorld>().unwrap().snapshot();
            saved.push((
                tick,
                first.world.snapshot_ron().unwrap(),
                physics,
                first.next,
            ));
        }
        first.tick(plan(tick));
        states.push(state(&first));
    }
    for (from, components, physics, next) in &saved {
        first.world.restore_ron(components).unwrap();
        let world = first.world.resource_mut::<PhysicsWorld>().unwrap();
        world.restore(physics).unwrap();
        first.next = *next;
        for (tick, state_then) in states.iter().enumerate().skip(*from).take(10) {
            first.tick(plan(tick));
            assert_eq!(state(&first), *state_then, "from {from}, tick {tick}");
        }
    }
    for workers in [1, 4, 14] {
        let mut again = Lap::new(CAR, 14.0, workers);
        for (tick, state_then) in states.iter().enumerate() {
            again.tick(plan(tick));
            assert_eq!(state(&again), *state_then, "{workers} workers, tick {tick}");
        }
    }
}

#[test]
fn a_path_that_cannot_be_followed_is_refused() {
    let line = [at(0.0, 0.0, 0.0), at(0.0, 0.0, -10.0)];
    let refused = |points: &[WorldPos], speed: f32| {
        matches!(
            KinematicPath::new(points, speed),
            Err(VehicleError::InvalidPath(_))
        )
    };
    assert!(refused(&line[..1], 5.0));
    assert!(refused(&line, -1.0) && refused(&line, f32::NAN));
    assert!(refused(&[line[0], line[0]], 5.0));
    assert!(refused(&[line[0], at(0.0, 5.0, -2.0)], 5.0), "too steep");
    assert!(refused(&[line[0], at(f32::NAN, 0.0, 0.0)], 5.0));

    let mut path = KinematicPath::new(&line, 5.0).unwrap().starting_at(9.0);
    assert!(path
        .extend(&[at(0.0, 0.0, -20.0), at(0.0, 0.0, -20.0)])
        .is_err());
    assert_eq!((path.points().len(), path.left_m()), (2, 1.0));
    path.extend(&[at(0.0, 0.0, -20.0), at(10.0, 0.0, -20.0)])
        .unwrap();
    let mut path = path.starting_at(15.0);
    path.drop_passed(4.0);
    assert_eq!(path.points().len(), 3);
    assert_eq!((path.travelled_m(), path.left_m()), (5.0, 15.0));
}

/// At the end of its path a vehicle stands, and goes on when there is more.
#[test]
fn a_vehicle_stands_at_the_end_of_its_path() {
    let mut world = world_of(0);
    let path = KinematicPath::new(&[at(0.0, 0.0, 0.0), at(0.0, 0.0, -10.0)], 10.0).unwrap();
    let spawn = VehicleSpawn {
        fidelity: Fidelity::Kinematic,
        ..VehicleSpawn::at(CAR, at(100.0, 0.0, 0.0))
    };
    let car = spawn_vehicle(&mut world, &spawn).unwrap();
    world.insert(car, path).unwrap();
    for _ in 0..30 {
        world.run_schedule();
    }
    assert!((velocity(&world, car).linear.z + 10.0).abs() < 1e-3);
    for _ in 0..60 {
        world.run_schedule();
    }
    assert_eq!(velocity(&world, car), Velocity::default());
    // Its front axle is at the end.
    let nose = desc(&world, CAR).axles[0].position[2];
    assert!((pose(&world, car).position.0.z as f32 + nose + 10.0).abs() < 1e-3);
    let more = [at(0.0, 0.0, -30.0)];
    let path = world.get_mut::<KinematicPath>(car).unwrap();
    path.extend(&more).unwrap();
    world.run_schedule();
    assert!((velocity(&world, car).linear.z + 10.0).abs() < 1e-3);
}

#[test]
fn the_metrics_are_the_stats() {
    let metrics = Metrics::new();
    let registry = MetricRegistry::new();
    registry.register_all(&VEHICLE_METRICS).unwrap();
    let stats = VehicleLodStats {
        full: 3,
        reduced: 2,
        kinematic: 9,
        over_full: 1,
        over_reduced: 1,
        changes: 4,
        waiting: 5,
    };
    stats.publish(&metrics);
    stats.publish(&metrics);
    assert_eq!(metrics.gauge("euc.vehicles.over_cap"), 2);
    assert_eq!(metrics.gauge("euc.vehicles.lod_waiting"), 5);
    assert_eq!(metrics.gauge("euc.vehicles.kinematic"), 9);
    assert_eq!(metrics.get("euc.vehicles.lod_change"), 8);
}

/// A game spawns traffic anywhere and gives it a path: being put there is no speed.
#[test]
fn a_vehicle_put_on_a_path_goes_as_fast_as_the_path() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 100.0);
    let path = |x: f32| KinematicPath::new(&[at(x, 0.0, 50.0), at(x, 0.0, -90.0)], 10.0).unwrap();
    let spawn = VehicleSpawn {
        fidelity: Fidelity::Kinematic,
        ..VehicleSpawn::at(CAR, at(500.0, 300.0, 0.0))
    };
    let car = spawn_vehicle(&mut world, &spawn).unwrap();
    world.insert(car, path(0.0)).unwrap();
    let along = |world: &World| {
        let Velocity { linear, angular } = velocity(world, car);
        assert!(
            (linear - Vec3::new(0.0, 0.0, -10.0)).length() < 0.01,
            "{linear:?}"
        );
        assert!(angular.length() < 0.01, "{angular:?}");
    };
    world.run_schedule();
    along(&world);
    world.run_schedule();
    along(&world);
    // Another path, 20 m to its side.
    world.insert(car, path(20.0)).unwrap();
    world.run_schedule();
    along(&world);
}

/// How many of the next `ticks` ticks step the vehicle's wheels.
fn steps_in(world: &mut World, vehicle: Entity, ticks: usize) -> usize {
    (0..ticks)
        .filter(|_| {
            let before = *world.get::<Wheels>(vehicle).unwrap();
            world.run_schedule();
            *world.get::<Wheels>(vehicle).unwrap() != before
        })
        .count()
}

/// Two ticks of 30 Hz would be too long a step.
#[test]
fn a_reduced_car_steps_every_other_tick_from_60_hz_up() {
    for (rate, steps) in [(30, 40), (60, 20), (120, 20)] {
        let mut world = world_at(0, rate);
        ground(&mut world, Quat::IDENTITY, 100.0);
        let y = ride_height(&desc(&world, CAR));
        let spawn = VehicleSpawn {
            fidelity: Fidelity::Reduced,
            velocity: Velocity {
                linear: Vec3::new(0.0, 0.0, -10.0),
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(CAR, at(0.0, y, 50.0))
        };
        let car = spawn_vehicle(&mut world, &spawn).unwrap();
        for _ in 0..rate {
            world.run_schedule();
        }
        assert_eq!(steps_in(&mut world, car, 40), steps, "{rate} Hz");
    }
}

/// A game that takes a moving car's body away and puts the car somewhere else gets a car that
/// stands there, not the wheels it had on the road.
#[test]
fn wheels_are_not_kept_through_a_move() {
    let mut world = world_of(0);
    ground(&mut world, Quat::IDENTITY, 200.0);
    let y = ride_height(&desc(&world, CAR));
    let car = stand(&mut world, CAR, 0.0, 0.0);
    world.remove::<VehicleLod>(car).unwrap();
    let to = |world: &mut World, fidelity, place, speed: f32| {
        world.get_mut::<Vehicle>(car).unwrap().fidelity = fidelity;
        *world.get_mut::<WorldTransform>(car).unwrap() = WorldTransform::at(place);
        let linear = Vec3::new(0.0, 0.0, -speed);
        let velocity = Velocity {
            linear,
            angular: Vec3::ZERO,
        };
        world.insert(car, velocity).unwrap();
        world.run_schedule();
    };
    // Off the road at 20 m/s, and then a parked one from one place to another.
    for speed in [20.0, 0.0] {
        to(&mut world, Fidelity::Full, at(0.0, y, 100.0), speed);
        for _ in 0..90 {
            world.run_schedule();
        }
        let here = pose(&world, car).position;
        let going = velocity(&world, car).linear.length();
        assert!((going - speed).abs() < 3.0, "{going}");
        world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Kinematic;
        world.run_schedule();
        assert_eq!(pose(&world, car).position, here);
        to(&mut world, Fidelity::Kinematic, at(50.0, y, 0.0), 0.0);
        to(&mut world, Fidelity::Full, at(50.0, y, 0.0), 0.0);
        let wheels = *world.get::<Wheels>(car).unwrap();
        assert!(
            wheels.states().iter().all(|w| w.spin_rad_s.abs() < 0.1),
            "{wheels:?}"
        );
        for _ in 0..60 {
            world.run_schedule();
        }
        let off = pose(&world, car).position.relative_to(at(50.0, y, 0.0));
        assert!(off.length() < 0.02, "{off:?}");
    }
}

/// Without its path a vehicle stands, and says so.
#[test]
fn a_vehicle_whose_path_is_taken_away_stands() {
    let mut lap = Lap::new(CAR, 14.0, 0);
    for _ in 0..30 {
        lap.tick(Fidelity::Kinematic);
    }
    assert!(velocity(&lap.world, lap.vehicle).linear.length() > 13.0);
    lap.world.remove::<KinematicPath>(lap.vehicle).unwrap();
    lap.world.run_schedule();
    let place = pose(&lap.world, lap.vehicle);
    assert_eq!(velocity(&lap.world, lap.vehicle), Velocity::default());
    look(&mut lap.world, place.position, Fidelity::Full);
    for _ in 0..10 {
        lap.world.run_schedule();
    }
    assert_eq!(fidelity(&lap.world, lap.vehicle), Fidelity::Full);
    let off = pose(&lap.world, lap.vehicle)
        .position
        .relative_to(place.position);
    assert!(off.length() < 0.02, "{off:?}");
}

/// A car that was placed without a path, 10 cm too high or too low, eases onto its springs before
/// it gets a body.
#[test]
fn a_car_without_a_path_eases_onto_its_springs() {
    for off in [0.1f32, -0.1] {
        let mut world = world_of(0);
        ground(&mut world, Quat::IDENTITY, 100.0);
        let y = ride_height(&desc(&world, CAR));
        let spawn = VehicleSpawn {
            fidelity: Fidelity::Kinematic,
            ..VehicleSpawn::at(CAR, at(0.0, y + off, 0.0))
        };
        let car = spawn_vehicle(&mut world, &spawn).unwrap();
        world.insert(car, VehicleLod::default()).unwrap();
        look(&mut world, WorldPos::ORIGIN, Fidelity::Full);
        let mut last = pose(&world, car).position.0.y;
        for tick in 0..240 {
            world.run_schedule();
            let now = pose(&world, car).position.0.y;
            assert!(
                (now - last).abs() < 0.25 / 60.0,
                "tick {tick}: {}",
                now - last
            );
            last = now;
        }
        assert_eq!(fidelity(&world, car), Fidelity::Full);
        assert!((last - f64::from(y)).abs() < 0.02, "{last} of {y}");
    }
}

/// A path comes back from a file as it was, or not at all.
#[test]
fn a_stored_path_is_checked() {
    let line = [at(0.0, 0.0, 0.0), at(0.0, 0.0, -10.0), at(0.0, 0.0, -20.0)];
    let path = KinematicPath::new(&line, 5.0).unwrap().starting_at(12.0);
    let stored = serde_json::to_value(&path).unwrap();
    let read = |value| serde_json::from_value::<KinematicPath>(value);
    assert_eq!(read(stored.clone()).unwrap(), path);
    for (field, value) in [
        ("length_m", serde_json::json!(-1.0)),
        ("travelled_m", serde_json::json!(30.0)),
        ("travelled_m", serde_json::json!(-1.0)),
        ("before_m", serde_json::json!(1e300)),
        ("segment", serde_json::json!(2)),
        ("points", serde_json::json!([[0.0, 0.0, 0.0]])),
        (
            "points",
            serde_json::json!([[0.0, 0.0, 0.0], [0.0, 1e300, 0.0], [0.0, 0.0, 1.0]]),
        ),
    ] {
        let mut wrong = stored.clone();
        wrong[field] = value;
        assert!(read(wrong).is_err(), "{field}");
    }
    // Neither does a distance that is not a number move it.
    let still = path.clone().starting_at(f32::NAN);
    assert_eq!(still, path);
}
