//! GAME-74: putting vehicles on a grid, or back on a track: all or none, on their springs.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorldDesc, RigidBody, ShapeRef, Velocity, WorldTransform,
};
use euc_vehicles::{
    damage_vehicle, examples, place_vehicle, place_vehicles, spawn_standing_vehicle, spawn_vehicle,
    vehicle_pose, Fidelity, KinematicPath, Vehicle, VehicleDamage, VehicleDesc, VehicleError,
    VehicleInput, VehicleModel, VehicleModels, VehiclePlace, VehicleSettings, VehicleSpawn,
    VehicleWater, VehiclesPlugin, Wheels,
};

struct Yard {
    world: World,
    models: u128,
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

impl Yard {
    /// 400 m of ground whose top goes through the origin.
    fn new(tilt: Quat) -> Self {
        let mut world = World::new(WorldDesc::default());
        let physics = PhysicsPlugin::new(PhysicsWorldDesc::default());
        physics.install(&mut world).unwrap();
        VehiclesPlugin.install(&mut world).unwrap();
        let mut yard = Self { world, models: 0 };
        let place = WorldTransform {
            position: WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::Y)),
            rotation: tilt,
        };
        yard.solid(place, Vec3::new(200.0, 1.0, 200.0));
        yard
    }

    fn solid(&mut self, place: WorldTransform, half: Vec3) -> Entity {
        let entity = self.world.spawn();
        self.world.insert(entity, place).unwrap();
        let collider = Collider::new(ShapeRef::cuboid(half));
        self.world.insert(entity, collider).unwrap();
        entity
    }

    fn vehicle(&mut self, desc: &VehicleDesc, at: WorldPos) -> Entity {
        self.models += 1;
        let id = AssetId(self.models);
        let models = self.world.resource_mut::<VehicleModels>().unwrap();
        models.insert(id, VehicleModel::new(desc.clone()).unwrap());
        spawn_vehicle(&mut self.world, &VehicleSpawn::at(id, at)).unwrap()
    }

    fn hold(&mut self, vehicle: Entity) {
        *self.world.get_mut::<VehicleInput>(vehicle).unwrap() = VehicleInput {
            brake: 1.0,
            handbrake: true,
            ..VehicleInput::default()
        };
    }

    fn steps(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.world.run_schedule();
        }
    }

    fn at(&self, vehicle: Entity) -> WorldTransform {
        *self.world.get::<WorldTransform>(vehicle).unwrap()
    }
}

fn place(vehicle: Entity, at: WorldPos, yaw: f32) -> VehiclePlace {
    VehiclePlace { vehicle, at, yaw }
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
fn every_vehicle_stands_at_once_where_it_is_put() {
    let slope = Quat::from_axis_angle(Vec3::X, 0.1);
    for tilt in [Quat::IDENTITY, slope] {
        for (name, desc) in land() {
            // Along the slope and across it; from the air, on its side, asleep and Reduced.
            for (yaw, case) in [(0.0, 0), (1.57, 1), (3.0, 2), (-0.7, 3)] {
                let mut yard = Yard::new(tilt);
                let vehicle = yard.vehicle(&desc, at(0.0, 3.0, 40.0));
                yard.hold(vehicle);
                match case {
                    1 => {
                        yard.steps(60);
                        let mut lying = yard.at(vehicle);
                        lying.rotation = Quat::from_axis_angle(Vec3::Z, 1.57);
                        lying.position = lying.position.offset(Vec3::Y * 1.5);
                        yard.world.insert(vehicle, lying).unwrap();
                        yard.steps(120);
                    }
                    2 => yard.steps(400),
                    3 => {
                        let is = yard.world.get_mut::<Vehicle>(vehicle).unwrap();
                        is.fidelity = Fidelity::Reduced;
                        yard.steps(61);
                    }
                    _ => yard.steps(1),
                }
                let on =
                    |x: f32, z: f32| WorldPos::ORIGIN.offset(tilt.rotate(Vec3::new(x, 0.0, z)));
                let asked = on(8.0, -20.0);
                // A little off the ground, as a grid that is drawn by hand.
                let off = asked.offset(Vec3::Y * [0.0, 1.2, -1.2, 0.3][case]);
                place_vehicle(&mut yard.world, place(vehicle, off, yaw)).unwrap();
                let put = yard.at(vehicle);
                let what = format!("{name}, case {case}, tilted {}", tilt.x);
                let level = put.position.relative_to(asked);
                assert!(
                    level.x.hypot(level.z) < 0.15 && level.y > 0.1,
                    "{what}: {level:?}"
                );
                let nose = put.rotation.rotate(-Vec3::Z);
                let wanted = Quat::from_axis_angle(Vec3::Y, yaw).rotate(-Vec3::Z);
                assert!(nose.dot(wanted) > 0.99, "{what}: points {nose:?}");
                yard.hold(vehicle);
                yard.steps(180);
                let moved = yard.at(vehicle).position.relative_to(put.position).length();
                // The bicycle and the truck give 2.2 cm on the slope.
                let most = if tilt == slope { 0.025 } else { 0.02 };
                assert!(moved < most, "{what}: {moved} m from where it was put");
                let wheels = yard.world.get::<Wheels>(vehicle).unwrap();
                assert!(!wheels.has_fallen(), "{what}");
            }
        }
    }
}

#[test]
fn one_that_cannot_be_placed_leaves_all_where_they_are() {
    let car = examples::car().unwrap();
    let mut yard = Yard::new(Quat::IDENTITY);
    let cars: Vec<Entity> = (0..3)
        .map(|i| yard.vehicle(&car, at(5.0 * f64::from(i), 0.85, 0.0)))
        .collect();
    let wall = WorldTransform::at(at(0.0, 1.0, 50.0));
    yard.solid(wall, Vec3::new(4.0, 1.0, 0.2));
    let roof = WorldTransform::at(at(50.0, 1.0, 50.0));
    yard.solid(roof, Vec3::new(4.0, 0.1, 4.0));
    let standing = yard.vehicle(&car, at(30.0, 0.85, 30.0));
    yard.steps(60);
    let before: Vec<_> = cars.iter().map(|car| yard.at(*car)).collect();
    let good = [
        place(cars[0], at(-30.0, 0.0, 0.0), 0.0),
        place(cars[1], at(-30.0, 0.0, 10.0), 0.0),
    ];
    for (why, last) in [
        ("over the edge", place(cars[2], at(199.5, 0.0, 0.0), 1.57)),
        ("high up", place(cars[2], at(0.0, 9.0, 30.0), 0.0)),
        ("in a wall", place(cars[2], at(0.0, 0.0, 50.5), 0.0)),
        ("under a low roof", place(cars[2], at(50.0, 0.0, 50.0), 0.0)),
        ("on another", place(cars[2], at(30.5, 0.0, 30.0), 0.5)),
        (
            "on one placed too",
            place(cars[2], at(-29.0, 0.0, 1.0), 0.3),
        ),
        ("nowhere", place(cars[2], at(f64::NAN, 0.0, 0.0), 0.0)),
        ("twice", place(cars[0], at(60.0, 0.0, 0.0), 0.0)),
    ] {
        let all = [good[0], good[1], last];
        let refused = place_vehicles(&mut yard.world, &all, &[]);
        assert!(
            matches!(refused, Err(VehicleError::CannotPlace(e, _)) if e == last.vehicle),
            "{why}: {refused:?}"
        );
        let now: Vec<_> = cars.iter().map(|car| yard.at(*car)).collect();
        assert_eq!(now, before, "{why}");
    }
    // The one that stands there is about to go as well.
    let there = place(cars[2], at(30.5, 0.0, 30.0), 0.5);
    place_vehicles(&mut yard.world, &[there], &[standing]).unwrap();
}

#[test]
fn a_full_grid_changes_places_and_stands_close() {
    let mut yard = Yard::new(Quat::IDENTITY);
    let car = examples::car().unwrap();
    let half = car.chassis.half_extents_m;
    // Side by side with 20 cm between them.
    let slot = |i: usize| {
        let x = f64::from(2.0 * half[0] + 0.2) * (i % 4) as f64;
        at(x, 0.0, f64::from(2.0 * half[2] + 0.2) * (i / 4) as f64)
    };
    let cars: Vec<Entity> = (0..8)
        .map(|i| yard.vehicle(&car, slot(i).offset(Vec3::Y * 0.85)))
        .collect();
    yard.steps(60);
    // Each goes where the next one stands, and is in nobody's way.
    let places: Vec<_> = (0..8)
        .map(|i| place(cars[i], slot((i + 1) % 8), 0.0))
        .collect();
    place_vehicles(&mut yard.world, &places, &[]).unwrap();
    let put: Vec<_> = cars.iter().map(|car| yard.at(*car).position).collect();
    for car in &cars {
        yard.hold(*car);
    }
    yard.steps(120);
    for (i, car) in cars.iter().enumerate() {
        let moved = yard.at(*car).position.relative_to(put[i]).length();
        assert!(moved < 0.02, "{i}: {moved} m");
        let from = put[i].relative_to(slot((i + 1) % 8));
        assert!(from.x.hypot(from.z) < 0.01);
    }
}

#[test]
fn what_is_broken_or_on_a_path_is_not_placed_and_damage_stays() {
    let mut yard = Yard::new(Quat::IDENTITY);
    let desc = examples::car().unwrap();
    let car = yard.vehicle(&desc, at(0.0, 0.85, 0.0));
    yard.steps(10);
    let there = place(car, at(20.0, 0.0, 0.0), 0.0);
    let share = |yard: &Yard| {
        let damage = yard.world.get::<VehicleDamage>(car).unwrap();
        damage.shares().to_vec()
    };
    if !desc.damage.components.is_empty() {
        let half = desc.damage.components[0].max_health * 0.5;
        let part = euc_vehicles::DamageComponentId(0);
        damage_vehicle(&mut yard.world, car, part, half, None).unwrap();
        yard.steps(1);
        let before = share(&yard);
        place_vehicle(&mut yard.world, there).unwrap();
        yard.steps(1);
        assert_eq!(share(&yard), before);
        assert!(before[0] < 1.0);
    }
    let path = KinematicPath::new(&[at(0.0, 0.0, 0.0), at(0.0, 0.0, -50.0)], 5.0).unwrap();
    yard.world.insert(car, path).unwrap();
    let refused = place_vehicle(&mut yard.world, there);
    assert!(matches!(refused, Err(VehicleError::CannotPlace(..))));
    let none = yard.world.spawn();
    let refused = place_vehicle(&mut yard.world, place(none, at(0.0, 0.0, 0.0), 0.0));
    assert_eq!(refused, Err(VehicleError::NoChassis(none)));
}

#[test]
fn a_moving_vehicle_is_put_at_rest_and_what_drives_over_the_place_is_in_the_way() {
    let mut yard = Yard::new(Quat::IDENTITY);
    let car = yard.vehicle(&examples::car().unwrap(), at(0.0, 0.85, 0.0));
    let ahead = Velocity {
        linear: Vec3::new(0.0, 0.0, -20.0),
        angular: Vec3::ZERO,
    };
    yard.world.insert(car, ahead).unwrap();
    yard.steps(30);
    assert!(yard.at(car).position.0.z < -5.0);
    let there = place(car, at(0.0, 0.0, 0.0), 0.0);
    let ball = yard.solid(
        WorldTransform::at(at(0.0, 0.8, 0.0)),
        Vec3::new(0.3, 0.3, 0.3),
    );
    yard.world.insert(ball, RigidBody::dynamic()).unwrap();
    yard.steps(1);
    assert!(place_vehicle(&mut yard.world, there).is_err());
    yard.world.despawn(ball).unwrap();
    yard.steps(1);
    place_vehicle(&mut yard.world, there).unwrap();
    let put = yard.at(car).position;
    yard.steps(60);
    assert!(yard.at(car).position.relative_to(put).length() < 0.02);
}

#[test]
fn a_boat_is_put_on_the_water() {
    for desc in [
        examples::boat().unwrap(),
        examples::speedboat().unwrap(),
        examples::jet_ski().unwrap(),
    ] {
        let mut yard = Yard::new(Quat::IDENTITY);
        let boat = yard.vehicle(&desc, at(0.0, 12.0, 0.0));
        let sea = |yard: &mut Yard, level: Option<f64>| {
            let water = yard.world.resource_mut::<VehicleWater>().unwrap();
            water.sea_level_m = level;
        };
        sea(&mut yard, None);
        let there = place(boat, at(20.0, 10.0, 0.0), 1.0);
        let refused = place_vehicle(&mut yard.world, there);
        assert!(refused.is_err(), "there is no water");
        sea(&mut yard, Some(10.0));
        yard.steps(2);
        for off in [0.0, 0.4, -0.4] {
            let asked = VehiclePlace {
                at: there.at.offset(Vec3::Y * off),
                ..there
            };
            place_vehicle(&mut yard.world, asked).unwrap();
            let put = yard.at(boat).position;
            yard.steps(180);
            let moved = yard.at(boat).position.relative_to(put).length();
            assert!(moved < 0.05, "{moved} m, from {off} m off");
        }
    }
}

/// A yard with one model, after its first tick: before that no query sees the ground.
fn yard_with(tilt: Quat, id: AssetId, desc: &VehicleDesc) -> Yard {
    let mut yard = Yard::new(tilt);
    let models = yard.world.resource_mut::<VehicleModels>().unwrap();
    models.insert(id, VehicleModel::new(desc.clone()).unwrap());
    yard.steps(1);
    yard
}

#[test]
fn a_new_vehicle_stands_at_once() {
    let id = AssetId(77);
    let mut wrong = Vec::new();
    for slope in [0.0, 10.0f32.to_radians()] {
        let tilt = Quat::from_axis_angle(Vec3::X, slope);
        let asked = WorldPos::ORIGIN.offset(tilt.rotate(Vec3::new(8.0, 0.0, -20.0)));
        for (name, desc) in land() {
            // Its springs carry it a little higher than they were worked out to, and on a slope
            // its tyres bend and it leans.
            let (most_m, most_deg) = match (slope == 0.0, name) {
                (true, "truck") => (0.012, 3.0),
                (true, _) => (0.012, 2.0),
                (_, "truck" | "bicycle") => (0.07, 3.0),
                _ => (0.04, 2.0),
            };
            let (mut worst_m, mut worst_deg) = (0.0f32, 0.0f32);
            for fidelity in [Fidelity::Full, Fidelity::Reduced] {
                for yaw in [0.0, 0.8, 1.57, 3.0] {
                    let mut yard = yard_with(tilt, id, &desc);
                    let new = spawn_standing_vehicle(&mut yard.world, id, asked, yaw, fidelity);
                    let new = new.unwrap();
                    let (put, turned) = vehicle_pose(&yard.world, new).unwrap();
                    if slope == 0.0 {
                        let models = yard.world.resource::<VehicleModels>().unwrap();
                        let model = models.get(id).unwrap();
                        let high = model.rest_height_m();
                        let nose = turned.rotate(-Vec3::Z).y.asin() - model.rest_pitch_rad();
                        assert!(nose.abs() < 1e-3, "{name}: {nose} rad from its rest pitch");
                        let off = (put.relative_to(asked).y - high).abs();
                        assert!(off < 1e-3, "{name}: {off} m from its rest height");
                        // Its wheels carry it from the first tick.
                        let wheels = yard.world.get::<Wheels>(new);
                        let load_n: f32 = wheels
                            .map_or(0.0, |w| w.states().iter().map(|wheel| wheel.load_n).sum());
                        let carried = load_n / (desc.chassis.mass_kg * 9.81);
                        assert!(
                            (carried - 1.0).abs() < 0.1,
                            "{name}: {carried} of its weight"
                        );
                    }
                    for _ in 0..180 {
                        yard.steps(1);
                        let (is, now) = vehicle_pose(&yard.world, new).unwrap();
                        worst_m = worst_m.max(is.relative_to(put).length());
                        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                            let cos = now.rotate(axis).dot(turned.rotate(axis));
                            worst_deg = worst_deg.max(cos.min(1.0).acos().to_degrees());
                        }
                    }
                }
            }
            let says = format!(
                "{name} at {:.0} degrees: {:.1} mm, {worst_deg:.2} degrees",
                slope.to_degrees(),
                worst_m * 1e3
            );
            if worst_m > most_m || worst_deg > most_deg {
                wrong.push(says);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // None where there is no ground or no room, nor of a model that is not there, and nothing is
    // left behind. The second of two in one tick sees the first.
    let mut yard = yard_with(Quat::IDENTITY, id, &examples::hatchback().unwrap());
    let empty = yard.world.entities().count();
    let mut new = |id, z| {
        let at = at(0.0, 0.0, z);
        spawn_standing_vehicle(&mut yard.world, id, at, 0.0, Fidelity::Reduced)
    };
    assert!(new(id, 300.0).is_err(), "there is no ground");
    assert!(new(AssetId(78), 0.0).is_err());
    assert!(new(id, f64::NAN).is_err());
    assert!(new(id, 0.0).is_ok());
    assert!(new(id, 0.0).is_err());
    assert!(new(id, 3.0).is_err());
    assert!(new(id, 6.0).is_ok());
    assert_eq!(yard.world.entities().count(), empty + 2);
}

#[test]
fn a_new_motorbike_is_on_its_stand_and_a_new_boat_stays() {
    let id = AssetId(77);
    // Across a slope, or it would stand upright by itself for a while.
    let tilt = Quat::from_axis_angle(Vec3::Z, 0.05);
    let mut yard = yard_with(tilt, id, &examples::motorbike().unwrap());
    let settings = yard.world.resource_mut::<VehicleSettings>().unwrap();
    settings.assists.balance = false;
    let there = at(0.0, 0.0, 0.0);
    let bike = spawn_standing_vehicle(&mut yard.world, id, there, 0.0, Fidelity::Reduced).unwrap();
    yard.steps(180);
    let (_, turned) = vehicle_pose(&yard.world, bike).unwrap();
    let up = turned.rotate(Vec3::Y).y;
    assert!(up > 0.99, "it leans: {up}");

    for desc in [examples::boat(), examples::speedboat(), examples::jet_ski()] {
        let mut yard = yard_with(Quat::IDENTITY, id, &desc.unwrap());
        let water = yard.world.resource_mut::<VehicleWater>().unwrap();
        water.sea_level_m = Some(10.0);
        yard.steps(1);
        let there = at(20.0, 10.0, 0.0);
        let boat = spawn_standing_vehicle(&mut yard.world, id, there, 1.0, Fidelity::Full);
        let boat = boat.unwrap();
        let put = yard.at(boat).position;
        yard.steps(600);
        let moved = yard.at(boat).position.relative_to(put).length();
        assert!(moved < 0.1, "{moved} m");
    }
}
