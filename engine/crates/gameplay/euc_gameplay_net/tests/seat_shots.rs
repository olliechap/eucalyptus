//! GAME-78: shooting from a vehicle's seat over a network. The client and the server have each shot
//! leave from the same place, and make the same of it.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/rides.rs"]
mod rides;

use std::collections::BTreeMap;

use cars::*;
use common::*;
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::{
    bail_out, change_seat, eye_of, look_angles_to, LeftSeat, Mountable, SeatFit, SeatShot,
    ShootArc, TagRegistry,
};
use euc_gameplay_net::hitreg::{arsenal, late_drawing, verdicts, HEAD_Y, RIFLE};
use euc_gameplay_net::{
    make_networked_weapon, place_networked_vehicle, NetPawn, NetProjectile, NetProjectileSpec,
    NetSeat, NetSeatFit,
};
use euc_gameplay_weapons::{
    hit_owner, ActiveWeapon, ShotImpact, Weapon, WeaponDef, WeaponFired, WeaponId, WeaponLibrary,
};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{HitResolved, HitVerdict, LagCompensator, Predicted};
use euc_physics::{drawn_transform, Velocity, WorldTransform};
use euc_replication::{NetId, ReplicationRegistry};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};
use euc_vehicles::{VehicleModel, VehicleModels};
use rides::*;

const ALL_ROUND: SeatShot = SeatShot::Arc(ShootArc::ALL_ROUND);
/// To the car's right only.
const RIGHT: SeatShot = SeatShot::Arc(ShootArc {
    yaw_deg: (-130.0, -50.0),
    pitch_deg: (-60.0, 60.0),
});

/// Player 0 shoots; player 1 gets in as well; player 2 stands beside the way.
fn place(i: usize) -> (WorldPos, f32) {
    match i {
        0 => doors(1),
        1 => doors(0),
        _ => (at(45.0, 0.0, -45.0), 0.0),
    }
}

/// Player 1 drives, with a bend, and player 0 gets in after them.
fn passenger(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 30..34) => &["use"],
        (0, 150..430) => &["fire"],
        (1, 10..14) => &["use"],
        (1, 60..200) => &["slot_1"],
        (1, 200..230) => &["slot_1", "aim"],
        (1, 230..260) => &["slot_1", "reload"],
        (1, 260..) => &["slot_1"],
        _ => &[],
    }
}

/// Player 0 drives. The throttle is the button that takes the weapon in slot 1.
fn driver(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 10..14) => &["use"],
        (0, 60..150) => &["slot_1"],
        (0, 150..200) => &["slot_1", "fire"],
        (0, 200..230) => &["slot_1", "aim", "fire"],
        (0, 230..260) => &["slot_1", "reload", "fire"],
        (0, 260..430) => &["slot_1", "fire"],
        (0, 430..) => &["slot_1"],
        _ => &[],
    }
}

const ROCKET: &str = r#"(
    name: "rocket",
    fire_mode: Auto,
    rpm: 120.0,
    delivery: Projectile(speed_mps: 60.0, gravity_scale: 0.0, radius_m: 0.05, lifetime_s: 1.5),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

fn fit(shoot: SeatShot) -> SeatFit {
    SeatFit {
        driver_shoots: shoot,
        passengers_shoot: shoot,
        ..SeatFit::default()
    }
}

fn arms(world: &mut World) {
    stage(world);
    // For a look across the driver.
    slab(world, at(10.0, 7.8, -45.0), Vec3::new(3.0, 1.0, 3.0));
    arsenal(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    let library = world.resource_mut::<WeaponLibrary>().unwrap();
    let rapid = |ron: &str, rpm: &str| {
        ron.replace(rpm, "rpm: 1200.0")
            .replace("name: \"", "name: \"rapid ")
    };
    for ron in [
        ROCKET.to_owned(),
        rapid(RIFLE, "rpm: 300.0"),
        rapid(ROCKET, "rpm: 120.0"),
        ROCKET
            .replace("radius_m", "inherits: 1.0, radius_m")
            .replace("name: \"", "name: \"thrown "),
    ] {
        library
            .add(WeaponDef::from_ron(&ron).unwrap(), &tags)
            .unwrap();
    }
}

/// The rocket that has the car's velocity.
const THROWN: u32 = 4;

/// The car with its centre of mass well behind its origin.
fn heavy_behind(world: &mut World) {
    let mut desc = car();
    desc.chassis.com_offset[2] = 0.5;
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(CAR, VehicleModel::new(desc).unwrap());
}

/// The car, and a weapon for player 0 in slot 1 for a driver and in slot 0 else.
fn car_and_weapon(
    world: &mut World,
    reg: &ReplicationRegistry,
    pawns: &[Entity],
    (shoot, def, slot): (SeatShot, u32, u8),
) {
    arms(world);
    if def == THROWN {
        heavy_behind(world);
    }
    park_car(world, reg, pawns);
    let car = vehicles(world)[0];
    for seat in &mut world.get_mut::<Mountable>(car).unwrap().seats {
        seat.shoot = shoot;
    }
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = world.spawn();
    let held = Weapon::new(WeaponId(def), pawns[0], &library).with_seed(7);
    world.insert(weapon, held).unwrap();
    world.insert(pawns[0], ActiveWeapon(weapon)).unwrap();
    let class = reg.class("weapon").unwrap();
    make_networked_weapon(world, weapon, pawns[0], slot, class).unwrap();
}

/// The look from where the player is drawn at the head of whoever stands beside the way.
fn at_the_head(world: &mut World, i: usize) -> Option<(f32, f32)> {
    at_the_head_of(world, i, |x| x > 40.0)
}

fn at_the_head_of(world: &mut World, i: usize, whose: fn(f64) -> bool) -> Option<(f32, f32)> {
    if i != 0 {
        return None;
    }
    let mut own = world.query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>();
    let own = own.iter(world).next()?;
    // Until then it looks at the door.
    world.get::<NetSeat>(own)?.seat()?;
    let mut others = world.query_filtered::<(Entity, &NetSeat), Without<Predicted>>();
    let on_foot = |(e, seat): (Entity, &NetSeat)| seat.seat().is_none().then_some(e);
    let mut others: Vec<Entity> = others.iter(world).filter_map(on_foot).collect();
    others.retain(|e| {
        let at = world.get::<WorldTransform>(*e);
        at.is_some_and(|at| whose(at.position.0.x))
    });
    let is = drawn_transform(world, *others.first()?)?;
    let point = is.position.offset(Vec3::UP * HEAD_Y);
    let eye = eye_of(world, own)?;
    let stands = world.get::<WorldTransform>(own)?.position;
    // The look goes by where the pawn is simulated, and the player by where it is drawn.
    let ahead = stands.relative_to(drawn_transform(world, own)?.position);
    let point = point.offset(ahead);
    Some(look_angles_to(world, own, eye, point))
}

fn riding(script: Script) -> Setup {
    Setup {
        server: |w, reg, pawns| car_and_weapon(w, reg, pawns, (ALL_ROUND, 0, 0)),
        client: |world| {
            arms(world);
            world.insert_resource(NetSeatFit(fit(ALL_ROUND)));
        },
        place: Some(place),
        aim: Some(at_the_head),
        client_netcode: Some(late_drawing),
        ..driving(script)
    }
}

fn from_the_back() -> Setup {
    riding(passenger)
}

fn at_the_wheel() -> Setup {
    Setup {
        server: |w, reg, pawns| car_and_weapon(w, reg, pawns, (ALL_ROUND, 0, 1)),
        ..riding(driver)
    }
}

/// Both sides' shots, by their numbers, and what the server made of them.
#[derive(Default)]
struct Shots {
    client: BTreeMap<u32, WorldPos>,
    server: BTreeMap<u32, WorldPos>,
    resolved: Vec<HitResolved>,
    impacts: Vec<(Option<Entity>, WorldPos)>,
}

impl Shots {
    fn frame(&mut self, ride: &mut Ride) {
        ride.scene.frame();
        ride.server(|w| {
            let fired = w.read_events::<WeaponFired>();
            self.server
                .extend(fired.iter().map(|f| (f.shot_seq, f.origin)));
            self.resolved.extend(w.read_events::<HitResolved>());
            let impacts = w.read_events::<ShotImpact>();
            let hit = |i: &ShotImpact| (i.hit.entity.map(|e| hit_owner(w, e)), i.hit.position);
            self.impacts.extend(impacts.iter().map(hit));
        });
        let w = ride.scene.clients[0].world.lock().unwrap();
        for f in w.read_events::<WeaponFired>() {
            // The last to have a number: one that was fired before is undone.
            self.client.insert(f.shot_seq, f.origin);
        }
    }

    fn run(ride: &mut Ride, frames: usize) -> Self {
        let mut shots = Self::default();
        for _ in 0..frames {
            shots.frame(ride);
        }
        shots
    }

    /// The shots that the two sides have more than 5 cm apart, and how many both had.
    fn apart(&self) -> (Vec<(u32, f32)>, usize) {
        let both = self.client.iter().filter_map(|(seq, client)| {
            let server = self.server.get(seq)?;
            Some((*seq, client.relative_to(*server).length()))
        });
        let both: Vec<(u32, f32)> = both.collect();
        let far = both.iter().copied().filter(|(_, d)| *d > 0.05);
        (far.collect(), both.len())
    }

    fn agree(&self, what: &str, ride: &Ride, share: f32, most_far: usize) {
        let (far, both) = self.apart();
        let counts = verdicts(&ride.scene)[0];
        let speed = ride.speed();
        println!("{what}: {both} shots, {far:?} m apart, {speed} m/s, {counts:?}");
        let target = ride.server(|w| w.get::<NetId>(ride.pawn(2)).unwrap().0);
        let right = |r: &&HitResolved| {
            let sure = matches!(r.verdict, HitVerdict::Confirmed { target: t, .. } if t == target);
            sure && r.claim.target == Some(target)
        };
        for r in self.resolved.iter().filter(|r| !right(r)) {
            println!("  shot {}: {:?} for {:?}", r.shot_seq, r.verdict, r.claim);
        }
        let sure = self.resolved.iter().filter(right).count();
        assert!(both >= 20 && self.resolved.len() >= 20, "{what}: {both}");
        assert!(far.len() <= most_far, "{what}: {far:?}");
        assert!(far.iter().all(|(_, d)| *d < 1.0), "{what}: {far:?}");
        let least = self.resolved.len() as f32 * share;
        assert!(sure as f32 >= least, "{what}: {sure}");
    }
}

fn both_agree(what: &str, setup: Setup, latency_ms: f32, loss: f32) {
    let mut ride = Ride::new(3, Link { latency_ms, loss }, setup);
    let shots = Shots::run(&mut ride, 500);
    assert!(ride.speed() > 15.0, "{} m/s", ride.speed());
    let what = format!("{what}, {latency_ms} ms, {loss}");
    // At 0 ms the server moves one view time into the band that it believes.
    shots.agree(&what, &ride, 0.95, usize::from(latency_ms == 0.0));
    let (car, driver) = (ride.car, ride.pawn(1));
    let aboard = ride.server(|w| seated(w, driver).is_some());
    for r in &shots.resolved {
        let trace = r.trace.unwrap();
        assert_eq!(trace.through[0], Some(car));
        assert_eq!(trace.through[1], aboard.then_some(driver));
    }
    ride.server(|w| {
        let lag = w.resource::<LagCompensator>().unwrap();
        assert_eq!(lag.stats().seats_unseen, 0);
    });
}

#[test]
fn a_passenger_shoots_from_where_they_see_themselves() {
    both_agree("passenger", from_the_back(), 0.0, 0.0);
}

#[test]
fn a_passenger_shoots_from_afar() {
    both_agree("passenger", from_the_back(), 50.0, 0.0);
}

#[test]
fn a_passenger_shoots_over_a_lossy_link() {
    both_agree("passenger", from_the_back(), 50.0, 0.02);
}

#[test]
fn a_driver_shoots_from_the_wheel() {
    both_agree("driver", at_the_wheel(), 0.0, 0.0);
}

#[test]
fn a_driver_shoots_over_a_lossy_link() {
    both_agree("driver", at_the_wheel(), 50.0, 0.02);
}

/// Rockets leave the car that they are fired in, on both sides, also as ticks are predicted again.
#[test]
fn a_passengers_rockets_leave_the_car() {
    let setup = Setup {
        server: |w, reg, pawns| car_and_weapon(w, reg, pawns, (ALL_ROUND, 1, 0)),
        ..from_the_back()
    };
    let link = Link {
        latency_ms: 50.0,
        loss: 0.02,
    };
    let mut ride = Ride::new(3, link, setup);
    let shots = Shots::run(&mut ride, 520);
    let (far, both) = shots.apart();
    let counts = verdicts(&ride.scene)[0];
    println!(
        "passenger rockets: {both}, {far:?}, {:?}, {counts:?}",
        shots.impacts
    );
    let (car, target) = (ride.car, ride.pawn(2));
    assert!(both >= 9 && far.is_empty(), "{both}, {far:?}");
    assert!(!shots.impacts.iter().any(|(on, _)| *on == Some(car)));
    let hit = shots.impacts.iter().filter(|(on, _)| *on == Some(target));
    assert!(hit.count() >= both / 2, "{:?}", shots.impacts);
}

/// With their weapon's `inherits`, a passenger's rockets have the car's velocity on both sides, each by
/// what that side knows of it.
#[test]
fn a_passengers_rockets_have_the_cars_velocity() {
    rockets_have_the_cars_velocity(false);
}

/// Put 2 m aside again and again, in every seventh tick: how far that is has no part in it.
#[test]
fn a_passengers_rockets_have_no_velocity_from_a_car_put_elsewhere() {
    rockets_have_the_cars_velocity(true);
}

fn rockets_have_the_cars_velocity(put_aside: bool) {
    let setup = Setup {
        server: |w, reg, pawns| car_and_weapon(w, reg, pawns, (ALL_ROUND, THROWN, 0)),
        client: |world| {
            arms(world);
            heavy_behind(world);
            world.insert_resource(NetSeatFit(fit(ALL_ROUND)));
        },
        ..from_the_back()
    };
    let mut ride = Ride::new(3, clean(50.0), setup);
    // By the shot's number, as first seen.
    let mut sides = [const { BTreeMap::<u32, (Vec3, f32)>::new() }; 2];
    let look = |w: &mut World, side: &mut BTreeMap<u32, (Vec3, f32)>| {
        let car = vehicles(w).first().copied();
        let speed = car.and_then(|car| w.get::<Velocity>(car));
        let speed = speed.map_or(0.0, |v| v.linear.length());
        let mut flying = w.query::<(&NetProjectileSpec, &NetProjectile)>();
        for (spec, flies) in flying.iter(w) {
            let new = (flies.velocity(), speed);
            side.entry(spec.shot_seq).or_insert(new);
        }
    };
    let car = ride.car;
    for frame in 0..480 {
        ride.scene.frame();
        if put_aside && frame > 140 && frame % 7 == 0 {
            ride.server(|w| {
                let is = *w.get::<WorldTransform>(car).unwrap();
                let aside = if frame % 2 == 0 { 2.0 } else { -2.0 };
                let to = WorldTransform {
                    position: is.position.offset(Vec3::new(aside, 0.0, 0.0)),
                    ..is
                };
                let velocity = *w.get::<Velocity>(car).unwrap();
                place_networked_vehicle(w, car, to, velocity).unwrap();
            });
        }
        ride.server(|w| look(w, &mut sides[0]));
        look(
            &mut ride.scene.clients[0].world.lock().unwrap(),
            &mut sides[1],
        );
    }
    let [server, client] = sides;
    let both = client
        .iter()
        .filter_map(|(k, c)| Some((c.0, *server.get(k)?)));
    let both: Vec<(Vec3, (Vec3, f32))> = both.collect();
    let apart = both.iter().map(|(c, (s, _))| (*c - *s).length());
    let apart = apart.fold(0.0, f32::max);
    println!("passenger thrown: {}, {apart} m/s apart", both.len());
    assert!(both.len() >= 9 && apart < 0.15);
    for (_, (went, speed)) in &both {
        // The car goes the way that is ahead of it, about -z, and the rocket at 60 m/s to who
        // stands there.
        let more = went.length() - 60.0;
        assert!(more.abs() <= speed + 1.0, "{went:?}, {speed}");
    }
    let (first, speed) = both[0].1;
    assert!(first.length() > 60.0 + speed * 0.5, "{first:?}, {speed}");
}

/// Somebody who jumps out is still on their seat in what a passenger sees, and in the past that the
/// server judges it in. A shot across that seat passes them, as before they left.
#[test]
fn a_shot_passes_who_has_just_jumped_out() {
    for def in [2, 3] {
        let server = if def == 2 {
            |w: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]| {
                car_and_weapon(w, reg, pawns, (ALL_ROUND, 2, 0));
            }
        } else {
            |w: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]| {
                car_and_weapon(w, reg, pawns, (ALL_ROUND, 3, 0));
            }
        };
        let setup = Setup {
            server,
            // So high that a look at them from the car goes through the driver's head.
            place: Some(|i| match i {
                2 => (at(10.0, 8.8, -45.0), 0.0),
                _ => place(i),
            }),
            aim: Some(|w, i| at_the_head_of(w, i, |x| x < 15.0)),
            script_for: Some(|i, t| match (i, t) {
                (0, 30..34) => &["use"],
                (0, 150..) => &["fire"],
                (1, 10..14) => &["use"],
                (1, 60..) => &["slot_1"],
                _ => &[],
            }),
            ..from_the_back()
        };
        let mut ride = Ride::new(3, clean(50.0), setup);
        let mut shots = Shots::default();
        let (car, driver) = (ride.car, ride.pawn(1));
        let (mut left_after, mut frames) = (None, 0);
        while frames < 40 {
            shots.frame(&mut ride);
            if left_after.is_some() {
                frames += 1;
                continue;
            }
            let abeam = ride.server(|w| w.get::<WorldTransform>(car).unwrap().position.0.z < -47.0);
            if abeam {
                left_after = shots.server.keys().last().copied();
                ride.server(|w| bail_out(w, driver)).unwrap();
            }
        }
        let after = |r: &&HitResolved| Some(r.shot_seq) > left_after;
        let through = |r: &&HitResolved| r.trace.is_some_and(|t| t.through.contains(&Some(driver)));
        let late = shots.resolved.iter().filter(after).filter(through).count();
        let hit = |e: Entity| {
            shots
                .impacts
                .iter()
                .filter(|(on, _)| *on == Some(e))
                .count()
        };
        println!(
            "passenger jumped {def}: {late}, {} at the driver",
            hit(driver)
        );
        if def == 2 {
            assert!(late > 2, "{late}");
            assert!(shots.apart().0.is_empty());
            // Once it is beside the car for the shooter too, it is hit.
            let id = |e: Entity| ride.server(|w| w.get::<NetId>(e).unwrap().0);
            let (left, stands) = (id(driver), id(ride.pawn(2)));
            let of = |who| {
                let sure = move |r: &&HitResolved| matches!(r.verdict, HitVerdict::Confirmed { target, .. } if target == who);
                shots.resolved.iter().filter(sure)
            };
            assert!(of(left).all(|r| after(&r) && !through(&r)) && of(left).count() > 2);
            // One may fall between the two ticks that a client hears of it in.
            let sure = of(left).count() + of(stands).count();
            assert!(sure + 1 >= shots.resolved.len(), "{sure}");
        } else {
            // It stands left of the car from x = 28.9 on, and sat at 29.6.
            let on_it = shots.impacts.iter().filter(|(on, _)| *on == Some(driver));
            let on_it: Vec<f64> = on_it.map(|(_, at)| at.0.x).collect();
            assert!(on_it.iter().all(|x| *x < 29.0), "{on_it:?}");
            assert!(hit(ride.pawn(2)) > 10, "{:?}", shots.impacts);
        }
    }
}

/// The trigger that was held as a player got in does nothing until it is let go, and then fires only
/// within the arc: the same on both sides, with the same rounds left.
#[test]
fn a_seat_shoots_within_its_arc_on_both_sides() {
    let setup = Setup {
        server: |w, reg, pawns| car_and_weapon(w, reg, pawns, (RIGHT, 0, 0)),
        client: |world| {
            arms(world);
            world.insert_resource(NetSeatFit(fit(RIGHT)));
        },
        script_for: Some(|i, t| match (i, t) {
            (0, 30..34) => &["use", "fire"],
            (0, 34..150 | 160..430) => &["fire"],
            (0, _) => &[],
            _ => passenger(i, t),
        }),
        ..from_the_back()
    };
    let mut ride = Ride::new(3, clean(50.0), setup);
    let mut shots = Shots::default();
    let mut early = 0;
    for frame in 0..500 {
        shots.frame(&mut ride);
        if frame == 145 {
            assert_eq!(ride.rides(0), Some(1));
            early = shots.server.len();
        }
    }
    let (far, both) = shots.apart();
    println!(
        "passenger arc: {early} early, {both} of {}, {far:?}",
        shots.server.len()
    );
    assert!(early <= 1, "{early}");
    // The person it looks at is ahead at first, and behind in the end.
    assert!((5..18).contains(&(both - early)), "{both}");
    let keys = |s: &BTreeMap<u32, WorldPos>| s.keys().copied().collect::<Vec<_>>();
    assert_eq!(keys(&shots.client), keys(&shots.server));
    assert!(far.is_empty(), "{far:?}");
    let pawn = ride.pawn(0);
    let rounds = |w: &mut World| {
        let mut held = w.query::<&Weapon>();
        let rounds: Vec<u16> = held.iter(w).map(|w| w.ammo_in_mag).collect();
        rounds
    };
    let server = ride.server(rounds);
    let client = rounds(&mut ride.scene.clients[0].world.lock().unwrap());
    assert_eq!(server, client);
    assert!(ride.server(|w| w.get::<NetSeat>(pawn).is_some_and(|s| !s.safe)));
}

/// From the wheel to the other seat at speed: from predicted to drawn late in one tick.
#[test]
fn a_driver_who_changes_seats_shoots_as_a_passenger() {
    let setup = Setup {
        script_for: Some(|i, t| match (i, t) {
            (0, 350..370) => &["slot_1"],
            (0, 370..600) => &["fire"],
            _ => driver(i, t),
        }),
        ..at_the_wheel()
    };
    let mut ride = Ride::new(3, clean(50.0), setup);
    let mut shots = Shots::default();
    let pawn = ride.pawn(0);
    let (mut before, mut speed) = (0, 0.0);
    for frame in 0..660 {
        shots.frame(&mut ride);
        if frame == 340 {
            (before, speed) = (shots.server.len(), ride.speed());
            ride.server(|w| change_seat(w, pawn, 1)).unwrap();
        }
    }
    assert_eq!(ride.rides(0), Some(1));
    assert!(before > 5 && shots.server.len() > before + 8, "{before}");
    println!("passenger changed at {speed} m/s");
    assert!(speed > 15.0, "{speed}");
    // In two the client's clock was put forward between the frame on screen and the shot, as for a
    // shooter on foot.
    shots.agree("changed seats", &ride, 0.95, 2);
}

/// The vehicle is put somewhere else on the way. No shot leaves from between the two places.
#[test]
fn a_passenger_shoots_on_as_the_vehicle_is_put_elsewhere() {
    let mut ride = Ride::new(3, clean(50.0), from_the_back());
    let mut shots = Shots::default();
    let car = ride.car;
    for frame in 0..500 {
        shots.frame(&mut ride);
        if frame == 300 {
            ride.server(|w| {
                let is = *w.get::<WorldTransform>(car).unwrap();
                let to = WorldTransform {
                    position: is.position.offset(Vec3::new(-60.0, 0.0, 0.0)),
                    ..is
                };
                let velocity = *w.get::<Velocity>(car).unwrap();
                place_networked_vehicle(w, car, to, velocity).unwrap();
            });
        }
    }
    let there = |at: &WorldPos| at.0.x < -20.0;
    assert!(shots.server.values().any(there) && !shots.server.values().all(there));
    let between = |at: &&WorldPos| (-20.0..20.0).contains(&at.0.x);
    assert_eq!(shots.server.values().filter(between).count(), 0);
    shots.agree("put elsewhere", &ride, 0.9, 0);
}

fn conditioner(latency_ms: f32) -> NetConditioner {
    let link = LinkModel {
        latency_ms,
        jitter: JitterModel::None,
        loss: LossModel::Random { p: 0.0 },
        ..LinkModel::default()
    };
    NetConditioner::symmetric(link, 11)
}

/// Anti-cheat is told what a shot went through as it was fired, also for a claim that comes late.
#[test]
fn a_late_claim_has_who_was_on_board_at_the_shot() {
    let mut ride = Ride::new(3, clean(20.0), from_the_back());
    let mut shots = Shots::default();
    let driver = ride.pawn(1);
    let mut left_after = 0;
    for frame in 0..500u32 {
        // Three frames in forty are six ticks late.
        let held = frame >= 200 && frame % 40 < 3;
        let mut link = conditioner(20.0);
        if held {
            link.upstream.latency_ms += 100.0;
        }
        let endpoint = &ride.scene.clients[0]._endpoint;
        endpoint.lock().unwrap().set_conditioner(&link);
        shots.frame(&mut ride);
        if frame == 300 {
            left_after = *shots.server.keys().last().unwrap();
            ride.server(|w| bail_out(w, driver)).unwrap();
        }
    }
    let late = shots.resolved.iter().filter(|r| r.late_by_ticks > 0);
    let late = late.count();
    let traced = shots.resolved.iter().filter_map(|r| Some((r, r.trace?)));
    let traced: Vec<_> = traced.collect();
    println!(
        "passenger late: {late}, {} traced, {left_after}",
        traced.len()
    );
    assert!(late > 0 && traced.len() > 10);
    let left = ride.server(|w| *w.get::<LeftSeat>(driver).unwrap());
    for (r, trace) in traced {
        assert_eq!(trace.through[0], Some(ride.car));
        // Until the shooter sees them outside.
        let aboard = trace.view.tick <= left.tick;
        assert!(aboard || r.shot_seq > left_after);
        assert_eq!(trace.through[1], aboard.then_some(driver), "{}", r.shot_seq);
    }
}
