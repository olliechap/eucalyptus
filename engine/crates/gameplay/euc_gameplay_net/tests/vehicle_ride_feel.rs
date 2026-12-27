//! GAME-73: what a player and their client feel of a seat in a networked vehicle: the camera, the
//! corrections, the weapon in their hands, a vehicle that is not there yet, and the wire.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/rides.rs"]
mod rides;

use std::f32::consts::FRAC_PI_2;

use cars::*;
use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::camera::{CameraRig, CameraView};
use euc_gameplay::{
    bail_out, seats_of, start_mount_on, CombatPlugin, RespawnPoint, RespawnRequest, SeatFit,
    TagRegistry, TagTable,
};
use euc_gameplay_net::{make_networked_weapon, NetPawn, NetVehicle, NetWeapon};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{drawn_transform, Collider, RigidBody, ShapeRef, WorldTransform};
use euc_replication::ReplicationRegistry;
use euc_vehicles::{VehicleInput, VehicleModel, VehicleModels};
use rides::*;

/// How far client `i` draws the car from where the server has it.
fn car_apart(ride: &Ride, i: usize) -> f32 {
    let car = here(&ride.scene, i, ride.car).unwrap();
    let is = ride.server(|w| w.get::<WorldTransform>(ride.car).unwrap().position);
    let w = ride.scene.clients[i].world.lock().unwrap();
    let drawn = drawn_transform(&w, car).unwrap().position;
    drawn.relative_to(is).length()
}

/// One who walks up to the door and presses `use` on the way, once the client's clock has settled:
/// at 75 ms that takes a while (NETC-61).
fn walks_in(_: usize, t: u64) -> &'static [&'static str] {
    match t.wrapping_sub(400) {
        0..6 => &["move_forward"],
        6..10 => &["move_forward", "use"],
        10..60 => &["move_forward"],
        _ => &[],
    }
}

fn further_off(_: usize) -> (WorldPos, f32) {
    (at(27.2, 0.0, 0.0), -FRAC_PI_2)
}

/// Steps a frame, and counts client 0's corrections of its pawn. Those of the car are small.
fn corrections(ride: &mut Ride) -> usize {
    let before = ride.scene.rollbacks(0);
    ride.scene.frame();
    if ride.scene.rollbacks(0) == before {
        return 0;
    }
    let report = ride.scene.clients[0]
        .netcode
        .inspect(|p, _, _| p.last_report().clone())
        .unwrap();
    let of = |name: &str| {
        let mut names = report.components_mismatched.iter();
        names.any(|is| is.ends_with(name))
    };
    if of("NetPawn") || of("NetPawnMotion") || of("NetSeat") {
        return 1;
    }
    assert!(report.max_position_error_m < 0.05, "{report:?}");
    0
}

/// Getting in is one correction of the pawn. While it sits there is none, and getting out is a
/// teleport, which is none either.
#[test]
fn getting_in_on_the_way_is_one_correction() {
    for latency in [25.0, 50.0, 75.0] {
        let setup = Setup {
            place: Some(further_off),
            ..riding_along(walks_in)
        };
        let mut ride = Ride::new(1, clean(latency), setup);
        let frames =
            |ride: &mut Ride, n: usize| -> usize { (0..n).map(|_| corrections(ride)).sum() };
        ride.scene.frames(400);
        let mut quick = 0.0f32;
        let mut in_ = 0;
        for _ in 0..60 {
            in_ += frames(&mut ride, 1);
            if ride.rides(0).is_none() {
                let pawn = ride.server(|w| *w.get::<NetPawn>(ride.pawn(0)).unwrap());
                quick = pawn.velocity().length();
            }
        }
        assert!(quick > 1.0, "it walked at {quick} m/s");
        assert_eq!(ride.rides(0), Some(0));
        let still = ride.server(|w| *w.get::<NetPawn>(ride.pawn(0)).unwrap());
        assert_eq!(still.velocity(), Vec3::ZERO);
        assert_eq!(in_, 1, "{latency} ms");
        assert_eq!(frames(&mut ride, 120), 0, "{latency} ms");
        ride.server(|w| bail_out(w, ride.pawn(0))).unwrap();
        assert_eq!(frames(&mut ride, 60), 0, "{latency} ms");
    }
}

/// Forward and the throttle all the way, in and out.
fn never_lets_go(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        10..14 | 28..32 => &["move_forward", "slot_1", "use"],
        _ => &["move_forward", "slot_1"],
    }
}

/// While the wheel of a standing car changes hands, a held throttle moves the car no further than the answer takes,
/// and nothing drives it after.
#[test]
fn a_throttle_held_through_getting_in_and_out_drives_nothing_on() {
    for (latency_ms, loss) in [(50.0, 0.0), (50.0, 0.05), (100.0, 0.0), (100.0, 0.05)] {
        let link = Link { latency_ms, loss };
        let mut ride = Ride::new(1, link, riding_along(never_lets_go));
        let mut most = 0.0f32;
        let mut sat = false;
        for _ in 0..260 {
            ride.scene.frame();
            sat |= ride.rides(0).is_some();
            most = most.max(car_apart(&ride, 0));
        }
        let place =
            |ride: &Ride| ride.server(|w| w.get::<WorldTransform>(ride.car).unwrap().position);
        let rests = place(&ride);
        ride.scene.frames(60);
        let crept = place(&ride).relative_to(rests).length();
        let apart = car_apart(&ride, 0);
        println!("{latency_ms} ms, loss {loss}: {most} m apart at the most, {apart} m at the end");
        assert!(sat);
        assert_eq!((ride.rides(0), ride.owner()), (None, None));
        let input = ride.server(|w| *w.get::<VehicleInput>(ride.car).unwrap());
        assert_eq!(input.throttle, 0.0);
        assert!(crept < 0.01, "loss {loss}: {crept}");
        assert!(most < 0.25, "loss {loss}: {most}");
        assert!(apart < 0.03, "loss {loss}: {apart}");
    }
}

fn third_person() -> CameraRig {
    CameraRig::default()
}

fn stays_a_while(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        80..84 | 200..204 => &["use"],
        _ => &[],
    }
}

/// The camera eases from the pawn to the seat and back; only a respawn is a cut.
#[test]
fn only_a_respawn_from_the_seat_cuts_the_camera() {
    let setup = Setup {
        frame_presentation: true,
        frames_per_tick: 3,
        camera: Some(third_person),
        ..riding_along(stays_a_while)
    };
    let mut ride = Ride::new(1, clean(50.0), setup);
    let view = |ride: &Ride| {
        let mut w = ride.scene.clients[0].world.lock().unwrap();
        let mut rigs = w.query::<(&CameraRig, &CameraView)>();
        let (rig, view) = rigs.iter(&w).next().unwrap();
        (rig.cuts, view.position)
    };
    ride.scene.frames(20);
    let (before, mut last) = view(&ride);
    let mut most = 0.0f32;
    let mut sat = 0;
    for _ in 0..280 {
        ride.scene.frame();
        sat += u32::from(ride.rides(0).is_some());
        let (_, now) = view(&ride);
        most = most.max(now.relative_to(last).length());
        last = now;
    }
    println!("{most} m in a tick at the most, {sat} ticks in the car");
    assert!(sat > 80);
    assert_eq!(ride.rides(0), None);
    assert_eq!(view(&ride).0, before);
    assert!(most < 0.5, "a jump of {most} m");

    let pawn = ride.pawn(0);
    ride.server(|w| start_mount_on(w, pawn, ride.car, 0))
        .unwrap();
    ride.scene.frames(60);
    assert_eq!(view(&ride).0, before);
    let point = RespawnPoint {
        position: at(-60.0, 0.0, 30.0),
        yaw: 0.0,
        checkpoint: None,
    };
    ride.server(|w| {
        w.insert(pawn, point).unwrap();
        w.insert(pawn, RespawnRequest).unwrap();
    });
    for _ in 0..40 {
        ride.scene.frame();
        let (_, now) = view(&ride);
        let from = |to: WorldPos| now.relative_to(to).length();
        let near = from(point.position).min(from(at(30.0, 0.0, 0.0)));
        assert!(near < 9.0, "{now:?} is between the two places");
    }
    let (cuts, now) = view(&ride);
    assert!(cuts > before);
    assert!(now.relative_to(point.position).length() < 6.0);
}

/// A slope of 15 degrees under the car and its doors.
fn hill(world: &mut World) {
    let slope = world.spawn();
    let place = WorldTransform {
        position: at(30.0, -0.2, 0.0),
        rotation: Quat::from_axis_angle(Vec3::X, 15.0f32.to_radians()),
    };
    world.insert(slope, place).unwrap();
    let half = Vec3::new(8.0, 0.2, 20.0);
    let slab = Collider::new(ShapeRef::cuboid(half));
    world.insert(slope, slab).unwrap();
}

/// A driver who gets out leaves the handbrake on, and the car stays where it is.
#[test]
fn a_car_that_was_left_on_a_slope_stays_there() {
    let setup = Setup {
        server: |world, reg, pawns| {
            open_car(world, reg, pawns);
            hill(world);
            let car = vehicles(world)[0];
            world.get_mut::<VehicleInput>(car).unwrap().handbrake = true;
        },
        client: |world| {
            using(world);
            hill(world);
        },
        place: Some(|_| (at(28.2, 0.1, 0.0), -FRAC_PI_2)),
        ..riding_along(in_and_out_again)
    };
    let mut ride = Ride::new(1, clean(50.0), setup);
    let mut sat = false;
    let mut left = None;
    let place = |ride: &Ride| ride.server(|w| w.get::<WorldTransform>(ride.car).unwrap().position);
    for _ in 0..360 {
        ride.scene.frame();
        sat |= ride.rides(0).is_some();
        if sat && ride.rides(0).is_none() && left.is_none() {
            left = Some(place(&ride));
        }
    }
    let input = ride.server(|w| *w.get::<VehicleInput>(ride.car).unwrap());
    assert!(input.handbrake && input.throttle == 0.0, "{input:?}");
    let crept = place(&ride).relative_to(left.unwrap()).length();
    assert!(crept < 0.05, "{crept} m");
}

/// With a hand on the handbrake.
fn in_and_out_again(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        10..14 | 80..84 => &["use", "slot_0"],
        _ => &["slot_0"],
    }
}

/// Where client `i` draws the pawn, if it draws it: on its seat, or not at all.
fn drawn_right(scene: &Scene, i: usize, pawn: Entity, car: Entity) {
    let Some(e) = here(scene, i, pawn) else {
        return;
    };
    {
        let w = scene.clients[i].world.lock().unwrap();
        if w.get::<WorldTransform>(e).is_none() {
            return;
        }
    }
    let off = off_seat(scene, i, pawn, car);
    assert!(off.is_some_and(|off| off < 1e-3), "client {i}: {off:?}");
}

/// In the car before anybody has joined: a player who comes back to their seat, and one who is
/// there for others.
#[test]
fn who_joins_sees_everybody_in_their_seats() {
    let setup = riding_along(|_, _| &[]);
    let mut scene = Scene::with(2, clean(50.0), false, setup);
    let car = vehicles(&mut scene.server_world.lock().unwrap())[0];
    let pawns = scene.pawns.clone();
    scene.frame();
    for (seat, pawn) in pawns.iter().enumerate() {
        let mut w = scene.server_world.lock().unwrap();
        start_mount_on(&mut w, *pawn, car, seat as u8).unwrap();
    }
    scene.frame();
    scene
        .try_connect_and_own_watched(|scene| {
            for i in 0..2 {
                for pawn in &pawns {
                    drawn_right(scene, i, *pawn, car);
                }
            }
        })
        .unwrap();
    let ride = Ride { scene, car };
    assert_eq!((ride.rides(0), ride.rides(1)), (Some(0), Some(1)));
    assert_eq!(ride.owner(), Some(0));
    for i in 0..2 {
        for pawn in &pawns {
            assert!(off_seat(&ride.scene, i, *pawn, car).unwrap() < 1e-3);
        }
    }
}

/// The client's world without the car's model.
fn no_model(world: &mut World) {
    slab(world, at(0.0, -1.0, 0.0), Vec3::new(500.0, 1.0, 500.0));
    CombatPlugin.install(world);
}

#[test]
fn a_model_that_comes_late_seats_them_when_it_is_here() {
    let setup = Setup {
        client: no_model,
        ..riding_along(|_, _| &[])
    };
    let mut ride = Ride::new(2, clean(50.0), setup);
    let car = ride.car;
    let (driver, other) = (ride.pawn(0), ride.pawn(1));
    ride.server(|w| {
        start_mount_on(w, driver, car, 0).unwrap();
        start_mount_on(w, other, car, 1).unwrap();
    });
    ride.scene.frames(60);
    let stood = [doors(0).0, doors(1).0];
    for i in 0..2 {
        for (pawn, stood) in [driver, other].into_iter().zip(stood) {
            // It stays where it was seen last.
            let e = here(&ride.scene, i, pawn).unwrap();
            let w = ride.scene.clients[i].world.lock().unwrap();
            let is = drawn_transform(&w, e).unwrap().position;
            assert!(is.relative_to(stood).length() < 0.1, "{is:?}");
        }
        let mut w = ride.scene.clients[i].world.lock().unwrap();
        let models = w.resource_mut::<VehicleModels>().unwrap();
        models.insert(CAR, VehicleModel::new(cars::car()).unwrap());
    }
    ride.scene.frames(30);
    for i in 0..2 {
        for pawn in [driver, other] {
            let off = off_seat(&ride.scene, i, pawn, car).unwrap();
            assert!(off < 1e-3, "client {i}: {off}");
        }
    }
}

/// In and out before the model came: everybody is in the scene as they were before.
#[test]
fn without_the_model_nobody_loses_their_body() {
    let setup = Setup {
        client: no_model,
        ..riding_along(|_, _| &[])
    };
    let mut ride = Ride::new(2, clean(50.0), setup);
    let bodies = |ride: &Ride| {
        [0, 1].map(|i| {
            let e = here(&ride.scene, i, ride.pawn(0)).unwrap();
            let w = ride.scene.clients[i].world.lock().unwrap();
            [
                w.get::<Collider>(e).is_some(),
                w.get::<RigidBody>(e).is_some(),
            ]
        })
    };
    let before = bodies(&ride);
    assert_eq!(before, [[false; 2], [true; 2]]);
    let pawn = ride.pawn(0);
    ride.server(|w| start_mount_on(w, pawn, ride.car, 0))
        .unwrap();
    ride.scene.frames(60);
    assert_eq!(bodies(&ride), [[false; 2]; 2]);
    ride.server(|w| bail_out(w, pawn)).unwrap();
    ride.scene.frames(60);
    assert_eq!(bodies(&ride), before);
}

/// The bytes a second that client `i` is sent of each component.
fn sent(ride: &Ride, i: usize, name: &str) -> u32 {
    let conn = ride.scene.conn(i).unwrap();
    let stats = ride.scene.replication.lock().unwrap();
    let stats = stats.client_stats(conn).unwrap();
    let of = |b: &&euc_replication::ByteCount| b.name.ends_with(name);
    stats
        .bytes_by_component
        .iter()
        .filter(of)
        .map(|b| b.bytes)
        .sum()
}

/// A pawn that sits in a car that drives costs what one costs that stands still.
#[test]
fn a_seat_costs_nothing_on_the_wire() {
    fn off_at_60(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            60.. => &["slot_1"],
            _ => &[],
        }
    }
    let mut costs = Vec::new();
    for seated in [false, true] {
        let mut ride = Ride::new(2, clean(0.0), riding_along(off_at_60));
        if seated {
            ride.server(|w| start_mount_on(w, ride.pawn(0), ride.car, 0))
                .unwrap();
        } else {
            own(&ride.scene, 0, ride.car);
        }
        ride.scene.frames(240);
        assert!(ride.speed() > 10.0);
        costs.push(["NetPawn", "NetPawnMotion", "NetSeat"].map(|name| sent(&ride, 1, name)));
    }
    println!("{costs:?} bytes a second");
    // An average over a while, rounded.
    let more = |i: usize| costs[1][i].abs_diff(costs[0][i]);
    assert!((0..3).all(|i| more(i) <= 1), "{costs:?}");
}

/// The car goes the same way to the bit whether its driver sits in it or stands beside it.
#[test]
fn a_rider_changes_nothing_of_the_drive() {
    fn along(_: usize, t: u64) -> &'static [&'static str] {
        drive(0, t.saturating_sub(20))
    }
    let mut paths = Vec::new();
    for seated in [false, true] {
        let mut ride = Ride::new(1, clean(50.0), riding_along(along));
        ride.server(|w| {
            let pawn = ride.pawn(0);
            if seated {
                start_mount_on(w, pawn, ride.car, 0).unwrap();
            }
        });
        if !seated {
            own(&ride.scene, 0, ride.car);
        }
        let mut log = Log::default();
        for _ in 0..300 {
            log.frame(&mut ride.scene, 0, ride.car);
        }
        assert!(ride.speed() > 5.0);
        paths.push(log.server);
    }
    let [stands, sits]: [std::collections::BTreeMap<u64, NetVehicle>; 2] =
        paths.try_into().unwrap();
    let first = stands.iter().zip(&sits).find(|(a, b)| a != b);
    assert!(first.is_none(), "{first:?}");
}

/// Two cars, one close behind the other at speed, each with a player at its wheel: nobody's client
/// takes the one in front for a pawn that stands on the road.
#[test]
fn a_driver_does_not_stop_the_car_behind() {
    let setup = Setup {
        server: |world, reg, _| {
            using(world);
            for z in [0.0, 5.0] {
                let car = spawn_car(world, reg, at(30.0, RIDE_M, z), 0.0);
                let seats = seats_of(&cars::car(), &SeatFit::default());
                world.insert(car, seats).unwrap();
            }
        },
        ..riding_along(|_, _| &["slot_1"])
    };
    let mut ride = Ride::new(2, clean(50.0), setup);
    let both = vehicles(&mut ride.scene.server_world.lock().unwrap());
    for (i, car) in both.iter().enumerate() {
        ride.server(|w| start_mount_on(w, ride.pawn(i), *car, 0))
            .unwrap();
    }
    let met = |ride: &Ride| {
        let of = |i: usize| {
            let netcode = &ride.scene.clients[i].netcode;
            netcode.inspect(|p, _, _| p.proxy_lead_stats().met).unwrap()
        };
        [of(0), of(1)]
    };
    ride.scene.frames(60);
    let before = met(&ride);
    ride.scene.frames(540);
    assert_eq!(met(&ride), before);
    assert!(ride.speed() > 30.0, "{} m/s", ride.speed());
}

const AUTO: &str = r#"(
    name: "auto",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 200,
    reload_secs: 1.0,
)"#;

const BURST: &str = r#"(
    name: "burst",
    fire_mode: Burst(count: 20),
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 200,
    reload_secs: 1.0,
)"#;

/// What both sides know of the weapons, before the car.
fn arms(world: &mut World) {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    let library = world.resource_mut::<WeaponLibrary>().unwrap();
    for text in [AUTO, BURST] {
        library
            .add(WeaponDef::from_ron(text).unwrap(), &tags)
            .unwrap();
    }
}

fn armed(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity], def: usize) {
    open_car(world, reg, pawns);
    arms(world);
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let class = reg.class("weapon").unwrap();
    let id = library.iter().nth(def).unwrap().0;
    let weapon = world.spawn();
    world
        .insert(weapon, Weapon::new(id, pawns[0], &library))
        .unwrap();
    world.insert(pawns[0], ActiveWeapon(weapon)).unwrap();
    make_networked_weapon(world, weapon, pawns[0], 0, class).unwrap();
}

fn with_an_arm(def: usize, script_for: Script) -> Ride {
    let setup = Setup {
        server: if def == 0 {
            |world, reg, pawns| armed(world, reg, pawns, 0)
        } else {
            |world, reg, pawns| armed(world, reg, pawns, 1)
        },
        client: |world| {
            using(world);
            arms(world);
        },
        ..riding_along(script_for)
    };
    Ride::new(1, clean(50.0), setup)
}

fn weapon(ride: &Ride) -> NetWeapon {
    ride.server(|w| {
        let mut weapons = w.query::<&NetWeapon>();
        *weapons.iter(w).next().unwrap()
    })
}

/// The shots of `ticks` ticks.
fn shots(ride: &mut Ride, ticks: u64) -> u32 {
    let before = weapon(ride).shot_seq;
    ride.scene.frames(ticks);
    weapon(ride).shot_seq - before
}

/// A trigger held through it all stays dead from the seat on, until it is let go after getting out.
#[test]
fn a_seat_takes_the_trigger_until_it_is_let_go() {
    fn holds(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            300..310 => &[],
            _ => &["fire"],
        }
    }
    let mut ride = with_an_arm(0, holds);
    assert!(shots(&mut ride, 40) > 2);
    let (pawn, car) = (ride.pawn(0), ride.car);
    ride.server(|w| start_mount_on(w, pawn, car, 0)).unwrap();
    ride.scene.frame();
    let corrected = ride.scene.rollbacks(0);
    assert_eq!(shots(&mut ride, 60), 0);
    ride.server(|w| bail_out(w, pawn)).unwrap();
    ride.scene.frame();
    assert_eq!(shots(&mut ride, 120), 0);
    // In and out, and no shot that the client thought it had fired.
    let corrected = ride.scene.rollbacks(0) - corrected;
    assert!(corrected <= 2, "{corrected} corrections");
    assert!(shots(&mut ride, 160) > 2);
}

/// Getting in ends a burst, and a reload goes on.
#[test]
fn a_seat_ends_a_burst_and_not_a_reload() {
    fn once(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            10..12 => &["fire"],
            _ => &[],
        }
    }
    let mut ride = with_an_arm(1, once);
    ride.scene.frames(30);
    assert!(weapon(&ride).burst_left > 5);
    let (pawn, car) = (ride.pawn(0), ride.car);
    ride.server(|w| start_mount_on(w, pawn, car, 1)).unwrap();
    ride.scene.frame();
    assert_eq!(weapon(&ride).burst_left, 0);
    assert_eq!(shots(&mut ride, 60), 0);
    ride.server(|w| bail_out(w, pawn)).unwrap();
    assert_eq!(shots(&mut ride, 60), 0);

    fn reloads(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            2..8 => &["fire"],
            20..23 => &["reload"],
            _ => &[],
        }
    }
    let mut ride = with_an_arm(0, reloads);
    for _ in 0..60 {
        ride.scene.frame();
        if weapon(&ride).reloading {
            break;
        }
    }
    assert!(weapon(&ride).reloading);
    let (pawn, car) = (ride.pawn(0), ride.car);
    ride.server(|w| start_mount_on(w, pawn, car, 0)).unwrap();
    ride.scene.frames(90);
    let after = weapon(&ride);
    assert!(!after.reloading);
    assert_eq!(after.ammo_in_mag, 200);
}
