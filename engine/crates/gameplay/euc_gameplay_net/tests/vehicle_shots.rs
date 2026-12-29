//! GAME-80: a player's shots at a networked vehicle that passes, and at who drives it, hit what the
//! player saw.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/rides.rs"]
mod rides;

use std::f32::consts::FRAC_PI_2;

use cars::*;
use common::*;
use euc_ecs::{Component, Entity, With, Without, World};
use euc_gameplay::{eye_of, look_angles_to, HitZoneCollider, Mountable, TagRegistry};
use euc_gameplay_net::hitreg::{arm_server, arsenal, late_drawing, verdicts, HEAD_Y};
use euc_gameplay_net::{make_networked_vehicle, make_networked_weapon, NetPawn, NetVehicle};
use euc_gameplay_weapons::{ActiveWeapon, ShotImpact, Weapon, WeaponDef, WeaponLibrary};
use euc_kernel::TickTime;
use euc_math::{Vec3, WorldPos};
use euc_netcode::{HitResolved, HitVerdict, NetcodeConfig, Predicted};
use euc_physics::{drawn_transform, Collider, PhysicsWorld};
use euc_replication::{NetId, Owner, ReplicationRegistry};
use euc_vehicles::{give_path_body, spawn_vehicle, Fidelity, KinematicPath, VehicleSpawn};
use rides::*;

/// Player 0 stands beside the way with a rifle; player 1 gets in at the wheel and drives past.
fn place(i: usize) -> (WorldPos, f32) {
    match i {
        0 => (at(42.0, 0.0, -45.0), 0.0),
        _ => doors(0),
    }
}

fn script(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 150..430) => &["fire"],
        (1, 10..14) => &["use"],
        (1, 60..) => &["slot_1"],
        _ => &[],
    }
}

fn server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    stage(world);
    arm_server(world, reg, pawns);
    park_car(world, reg, pawns);
}

fn client(world: &mut World) {
    stage(world);
    arsenal(world);
}

/// The shooter's look at `up` above the origin of the one other with a `T`, as drawn.
fn aim<T: Component>(world: &mut World, i: usize, up: f32) -> Option<(f32, f32)> {
    aim_from::<T>(world, i, Vec3::new(0.0, up, 0.0))
}

fn aim_from<T: Component>(world: &mut World, i: usize, arm: Vec3) -> Option<(f32, f32)> {
    if i != 0 {
        return None;
    }
    let mut own = world.query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>();
    let own = own.iter(world).next()?;
    let mut others = world.query_filtered::<Entity, (With<T>, Without<Predicted>)>();
    let other = others.iter(world).next()?;
    let is = drawn_transform(world, other)?;
    let point = is.position.offset(is.rotation.rotate(arm));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

fn at_the_hull(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim::<NetVehicle>(world, i, 0.0)
}

fn at_the_head(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim::<NetPawn>(world, i, HEAD_Y)
}

type Aim = fn(&mut World, usize) -> Option<(f32, f32)>;

fn passing_setup(aim: Aim) -> Setup {
    Setup {
        server,
        client,
        place: Some(place),
        aim: Some(aim),
        client_netcode: Some(late_drawing),
        ..driving(script)
    }
}

fn passing(aim: Aim, link: Link) -> Ride {
    Ride::new(2, link, passing_setup(aim))
}

/// What the server made of every shot.
fn fired(ride: &mut Ride) -> Vec<HitResolved> {
    let mut resolved = Vec::new();
    for _ in 0..500 {
        ride.scene.frame();
        ride.server(|w| resolved.extend(w.read_events::<HitResolved>()));
    }
    resolved
}

fn shots(ride: &mut Ride) -> Vec<HitResolved> {
    let resolved = fired(ride);
    assert_eq!(ride.rides(1), Some(0));
    assert!(ride.speed() > 15.0, "{} m/s", ride.speed());
    resolved
}

/// Nearly every claim is on `target`, and the server's own trace agrees.
fn agree(what: &str, ride: &Ride, resolved: &[HitResolved], target: Entity) {
    let counts = verdicts(&ride.scene)[0];
    println!("{what}: {counts:?}, {:?}", counts.agreement());
    let id = ride.server(|w| w.get::<NetId>(target).unwrap().0);
    let right = |r: &&HitResolved| {
        let sure = matches!(r.verdict, HitVerdict::Confirmed { target, .. } if target == id);
        sure && r.claim.target == Some(id) && r.rewind_ms > 0.0
    };
    let sure = resolved.iter().filter(right).count();
    for r in resolved.iter().filter(|r| !right(r)) {
        println!(
            "  shot {}: {:?} for {:?}, {} ms",
            r.shot_seq, r.verdict, r.claim, r.rewind_ms
        );
    }
    assert!(resolved.len() >= 20, "{what}: {}", resolved.len());
    assert!(sure * 20 >= resolved.len() * 19, "{what}: {sure}");
}

fn car_and_driver(latency_ms: f32, loss: f32) {
    let what = format!("{latency_ms} ms, {loss}");
    for (name, aim) in [("the car", at_the_hull as Aim), ("the driver", at_the_head)] {
        let mut ride = passing(aim, Link { latency_ms, loss });
        let resolved = shots(&mut ride);
        let target = match name {
            "the car" => ride.car,
            _ => ride.pawn(1),
        };
        agree(&format!("{name}, {what}"), &ride, &resolved, target);
    }
}

#[test]
fn a_shot_hits_the_car_that_passes_and_who_drives_it() {
    car_and_driver(0.0, 0.0);
}

#[test]
fn a_shot_from_afar_hits_the_car_that_passes_and_who_drives_it() {
    car_and_driver(50.0, 0.0);
}

#[test]
fn a_shot_over_a_lossy_link_hits_the_car_that_passes_and_who_drives_it() {
    car_and_driver(50.0, 0.02);
}

/// The car is parked across player 0's line, 8 m off, and player 1 crouches in its lee.
fn parked(i: usize) -> (WorldPos, f32) {
    match i {
        0 => (at(22.0, 0.0, 0.0), -FRAC_PI_2),
        _ => (at(33.0, 0.0, 0.0), 0.0),
    }
}

/// Something in the way of the car's middle, as player 0 sees it.
fn pillar(world: &mut World) {
    slab(world, at(26.0, 1.5, 0.0), Vec3::new(0.2, 1.5, 0.3));
}

fn at_the_bonnet(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_from::<NetVehicle>(world, i, Vec3::new(0.0, 0.0, -1.4))
}

fn at_the_feet(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim::<NetPawn>(world, i, 0.1)
}

/// A hull stops what is meant for somebody behind it, on both sides.
#[test]
fn a_car_stops_a_shot_at_who_is_behind_it() {
    let setup = Setup {
        place: Some(parked),
        aim: Some(at_the_feet),
        script_for: Some(|i, t| if i == 0 { script(0, t) } else { &[] }),
        ..passing_setup(at_the_feet)
    };
    let mut ride = Ride::new(2, clean(20.0), setup);
    let resolved = fired(&mut ride);
    agree("behind the car", &ride, &resolved, ride.car);
}

const ROCKET: &str = r#"(
    name: "rocket",
    fire_mode: Auto,
    rpm: 120.0,
    delivery: Projectile(speed_mps: 30.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.5),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

fn with_rockets(world: &mut World) {
    client(world);
    pillar(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    let library = world.resource_mut::<WeaponLibrary>().unwrap();
    library
        .add(WeaponDef::from_ron(ROCKET).unwrap(), &tags)
        .unwrap();
}

/// Player 0 has a launcher.
fn launcher(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    client(world);
    park_car(world, reg, pawns);
    pillar(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    let library = world.resource_mut::<WeaponLibrary>().unwrap();
    let id = library
        .add(WeaponDef::from_ron(ROCKET).unwrap(), &tags)
        .unwrap();
    let library = library.clone();
    let launcher = world.spawn();
    let weapon = Weapon::new(id, pawns[0], &library).with_seed(7);
    world.insert(launcher, weapon).unwrap();
    let class = reg.class("weapon").unwrap();
    make_networked_weapon(world, launcher, pawns[0], 0, class).unwrap();
    world.insert(pawns[0], ActiveWeapon(launcher)).unwrap();
}

fn grace() -> NetcodeConfig {
    let mut config = NetcodeConfig::default();
    config.lag_compensation.cover_grace_ms = 100;
    config
}

/// With the cover rule on, a car whose middle is behind a pillar is still hit at its bonnet, by a
/// rifle and by a rocket.
#[test]
fn a_car_with_its_middle_in_cover_is_hit_at_its_bonnet() {
    let setup = || Setup {
        client: with_rockets,
        server_netcode: Some(grace),
        place: Some(parked),
        ..passing_setup(at_the_bonnet)
    };
    let rifle = Setup {
        server: |world, reg, pawns| {
            server(world, reg, pawns);
            pillar(world);
        },
        script_for: Some(|i, t| if i == 0 { script(0, t) } else { &[] }),
        ..setup()
    };
    let mut ride = Ride::new(2, clean(20.0), rifle);
    let resolved = fired(&mut ride);
    agree("the bonnet", &ride, &resolved, ride.car);

    let rocket = Setup {
        server: launcher,
        script_for: Some(|i, t| if i == 0 { script(0, t) } else { &[] }),
        ..setup()
    };
    let mut ride = Ride::new(2, clean(20.0), rocket);
    let mut hit = Vec::new();
    for _ in 0..500 {
        ride.scene.frame();
        ride.server(|w| {
            hit.extend(
                w.read_events::<ShotImpact>()
                    .iter()
                    .map(|i| (i.hit.entity, i.hit.distance)),
            )
        });
    }
    let counts = verdicts(&ride.scene)[0];
    println!("rockets: {hit:?}, {counts:?}");
    assert!(hit.len() >= 8, "{}", hit.len());
    assert!(hit.iter().all(|(e, _)| *e == Some(ride.car)));
    assert_eq!(counts.projectile_in_cover, 0);
    assert_eq!(counts.projectile_hits as usize, hit.len());
}

/// Beside the car's doors: the driver, and a passenger.
fn all_in(i: usize) -> (WorldPos, f32) {
    match i {
        0 => place(0),
        _ => doors(i - 1),
    }
}

/// In the server's record a rider is on the seat, tick by tick, however fast the car is: the driver,
/// a passenger, and a passenger whose player is gone.
#[test]
fn a_rider_is_recorded_on_the_seat_of_the_same_tick() {
    let setup = Setup {
        place: Some(all_in),
        script_for: Some(|i, t| match (i, t) {
            (1 | 2, 10..14) => &["use"],
            (1, 60..) => &["slot_1"],
            _ => &[],
        }),
        ..passing_setup(at_the_hull)
    };
    let mut ride = Ride::new(3, clean(20.0), setup);
    let mut worst = 0.0f32;
    let mut seen = 0;
    for frame in 0..400 {
        ride.scene.frame();
        if frame < 80 {
            continue;
        }
        let riders = [ride.pawn(1), ride.pawn(2)];
        if frame == 240 {
            ride.server(|w| w.remove::<Owner>(riders[1]).unwrap());
        }
        ride.server(|w| {
            let hull = w.get::<Collider>(ride.car).unwrap();
            assert!(hull.hit_relevant);
            let local = hull.local;
            for rider in riders {
                let Some((_, seat)) = seated(w, rider) else {
                    continue;
                };
                let mut zones = w.query::<(Entity, &HitZoneCollider)>();
                let mut zones = zones.iter(w).filter(|(_, zone)| zone.owner == rider);
                let head = zones.next().unwrap().0;
                let seat = w.get::<Mountable>(ride.car).unwrap().seats[usize::from(seat)].offset;
                let physics = w.resource::<PhysicsWorld>().unwrap();
                let rewind = physics.rewind().unwrap();
                let newest = TickTime::new(rewind.newest_tick(), 0.0);
                let recorded = |e| {
                    let body = physics.body_of(e).unwrap();
                    rewind.pose_at(physics.colliders_of(body)[0], newest)
                };
                let (at, rotation) = recorded(ride.car).unwrap();
                let rotation = rotation * local.rotation.inverse();
                let car = at.offset(-rotation.rotate(local.translation));
                let up = seat.rotation.rotate(Vec3::new(0.0, HEAD_Y, 0.0));
                let want = car.offset(rotation.rotate(seat.translation + up));
                worst = worst.max(recorded(head).unwrap().0.relative_to(want).length());
                seen += 1;
            }
        });
    }
    println!("{worst} m at most, {seen} times, {} m/s", ride.speed());
    assert!(seen > 600 && ride.speed() > 15.0, "{seen}");
    assert!(worst < 0.02, "{worst}");
}

/// Twelve cars of the traffic (POP-28), 8 m from one to the next, at 14 m/s between player 0 and
/// player 1, who is aimed at all the time. They come by while player 0 fires.
fn traffic_between(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity], solid: bool) {
    stage(world);
    arm_server(world, reg, pawns);
    let points = [at(28.0, 0.0, 200.0), at(28.0, 0.0, -400.0)];
    for i in 0..12 {
        let spawn = VehicleSpawn {
            fidelity: Fidelity::Kinematic,
            ..VehicleSpawn::at(CAR, points[0])
        };
        let car = spawn_vehicle(world, &spawn).unwrap();
        let path = KinematicPath::new(&points, 14.0).unwrap();
        let path = path.starting_at(135.0 - 8.0 * i as f32);
        world.insert(car, path).unwrap();
        make_networked_vehicle(world, car, reg.class("vehicle").unwrap()).unwrap();
        if solid {
            give_path_body(world, car).unwrap();
        }
    }
}

fn shoots_through_traffic(latency_ms: f32, solid: bool) {
    let setup = Setup {
        server: if solid {
            |world, reg, pawns| traffic_between(world, reg, pawns, true)
        } else {
            |world, reg, pawns| traffic_between(world, reg, pawns, false)
        },
        place: Some(parked),
        script_for: Some(|i, t| if i == 0 { script(0, t) } else { &[] }),
        ..passing_setup(at_the_feet)
    };
    let mut ride = Ride::new(2, clean(latency_ms), setup);
    let resolved = fired(&mut ride);
    let behind = ride.pawn(1);
    let behind = ride.server(|w| w.get::<NetId>(behind).unwrap().0);
    let (mut agreed, mut cars, mut others) = (0, 0, 0);
    for shot in &resolved {
        let HitVerdict::Confirmed { target, .. } = shot.verdict else {
            println!("  {:?} for {:?}", shot.verdict, shot.claim);
            continue;
        };
        agreed += usize::from(shot.claim.target == Some(target));
        if target == behind {
            others += 1;
        } else {
            cars += 1;
        }
    }
    let all = resolved.len();
    println!(
        "{latency_ms} ms, bodies {solid}: {agreed} of {all} agreed, {cars} at cars, {others} behind"
    );
    assert!(all >= 20, "{all}");
    if solid {
        assert!(agreed * 20 >= all * 19 && cars >= 5);
    } else {
        assert_eq!(cars, 0);
        assert!(agreed * 20 < all * 19);
    }
}

#[test]
fn a_shot_stops_at_a_car_of_the_traffic() {
    // Each way: there and back it is 100 ms.
    for latency_ms in [0.0, 50.0] {
        shoots_through_traffic(latency_ms, true);
        shoots_through_traffic(latency_ms, false);
    }
}
