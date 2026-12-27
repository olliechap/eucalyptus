//! GAME-73: players get into a networked vehicle with their own `use`, drive, ride along and get
//! out, and everybody sees it.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/rides.rs"]
mod rides;

use cars::*;
use common::*;
use euc_animation::RiderSeat;
use euc_ecs::{Entity, Resource, ScheduleLabel, SystemDesc, World};
use euc_gameplay::{
    bail_out, change_seat, control_mode, request_use, riders_of, seat_of, seat_view, seats_of,
    start_mount_on, CharacterMovement, MountRefusal, Mountable, MovementMode, SeatFit,
};
use euc_gameplay_net::{
    make_networked_vehicle, NetPawn, NetSeat, NetViewKind, PLACE_RIDERS, PUBLISH_VEHICLES,
};
use euc_input::ControlMode;
use euc_math::Vec3;
use euc_netcode::{HostOwned, Predicted, ServerMotion};
use euc_physics::{
    drawn_transform, Collider, RigidBody, WorldTransform, PHYSICS_ACCESS, TRANSFORM_ACCESS,
};
use euc_replication::{NetId, NetOrigin, NetRelevancyParent, NetReplicate, NetViews, Owner};
use euc_vehicles::{spawn_vehicle, SeatRole, VehicleEvent, VehicleInput, VehicleSpawn};
use rides::*;

/// `use` at the start, and full throttle once in.
fn in_and_off(_: usize, t: u64) -> &'static [&'static str] {
    match t {
        10..14 => &["use"],
        60.. => &["slot_1"],
        _ => &[],
    }
}

fn first_only(i: usize, t: u64) -> &'static [&'static str] {
    if i == 0 {
        in_and_off(i, t)
    } else {
        &[]
    }
}

#[test]
fn a_player_gets_in_drives_and_is_seen_to() {
    for (latency, loss) in [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (50.0, 0.05)] {
        let what = format!("{latency} ms, {loss}");
        let link = Link {
            latency_ms: latency,
            loss,
        };
        let mut ride = Ride::new(2, link, riding_along(first_only));
        let mut log = Log::default();
        let mut worst = [0.0f32; 2];
        let mut from = None;
        for frame in 0..300 {
            ride.scene.frame();
            if ride.rides(0).is_some() && from.is_none() {
                from = Some(frame);
            }
            let settled = from.is_some_and(|from| frame > from + 50);
            if settled {
                log.look(&ride.scene, 0, ride.car);
                for (i, worst) in worst.iter_mut().enumerate() {
                    let off = off_seat(&ride.scene, i, ride.pawn(0), ride.car);
                    *worst = worst.max(off.unwrap_or(f32::INFINITY));
                }
            }
        }
        println!(
            "{what}: in at {from:?}, {} m/s, off the seat {worst:?}, corrections {:?}",
            ride.speed(),
            log.corrections
        );
        assert_eq!((ride.rides(0), ride.owner()), (Some(0), Some(0)), "{what}");
        assert!(ride.speed() > 15.0, "{what}");
        assert!(worst.iter().all(|off| *off < 1e-3), "{what}: {worst:?}");
        if loss == 0.0 {
            assert!(log.corrections.iter().all(|c| c.1 < 0.05), "{what}");
        }
        // Both clients know who drives; neither has a body for the pawn.
        for i in 0..2 {
            let pawn = here(&ride.scene, i, ride.pawn(0)).unwrap();
            let w = ride.scene.clients[i].world.lock().unwrap();
            assert_eq!(seat_of(&w, pawn).map(|s| s.1), Some(SeatRole::Driver));
            assert_eq!(control_mode(&w, pawn), ControlMode::Driving);
            assert!(w.get::<Collider>(pawn).is_none(), "{what}");
            assert_eq!(w.get::<Predicted>(pawn).is_some(), i == 0);
        }
        // The server has it in the car, for all who ask where it is.
        ride.server(|w| {
            let pawn = ride.pawn(0);
            let at = w.get::<WorldTransform>(pawn).unwrap().position;
            let car = *w.get::<WorldTransform>(ride.car).unwrap();
            let seat = w.get::<Mountable>(ride.car).unwrap().seats[0].offset;
            let want = car.position.offset(car.rotation.rotate(seat.translation));
            assert!(at.relative_to(want).length() < 1e-3);
            for is in [
                w.get::<NetOrigin>(pawn).unwrap().0,
                w.get::<ServerMotion>(pawn).unwrap().feet,
            ] {
                assert!(is.relative_to(at).length() < 1e-3, "{is:?}, not {at:?}");
            }
            assert_eq!(
                w.get::<NetRelevancyParent>(pawn),
                Some(&NetRelevancyParent(ride.car))
            );
            // Where it stood.
            let still = w.get::<NetPawn>(pawn).unwrap();
            let (stood, _) = doors(0);
            assert!(still.feet().relative_to(stood).length() < 0.5);
            assert_eq!(still.velocity(), Vec3::ZERO);
            let mut moves = w.get::<CharacterMovement>(pawn).unwrap().clone();
            (moves.mode, moves.grounded) = (MovementMode::Walking, true);
            still.load_into(&mut moves);
            assert_eq!(
                (moves.mode, moves.grounded),
                (MovementMode::External, false)
            );
        });
    }
}

/// In, and out again. At 100 ms and three frames a tick, the server hears nothing of a client's
/// first second.
fn in_and_out(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 80..84 | 210..214) => &["use"],
        _ => &[],
    }
}

/// Where client `i` draws the pawn of player 0: every frame it is on its seat, on its way to the
/// seat, or beside the car.
#[test]
fn whoever_gets_out_is_never_drawn_where_they_got_in() {
    for latency in [0.0, 50.0, 100.0] {
        let setup = Setup {
            frames_per_tick: 3,
            ..riding_along(in_and_out)
        };
        let mut ride = Ride::new(2, clean(latency), setup);
        let mut away = false;
        let (stood, _) = doors(0);
        for frame in 0..320 {
            ride.scene.frame();
            if ride.rides(0).is_some() && !away && frame > 130 {
                // The car is somewhere else now, with whoever sits in it.
                shove(&ride.scene, ride.car, Vec3::new(40.0, 0.0, 0.0), Vec3::ZERO);
                away = true;
            }
            if away && frame > 170 {
                for i in 0..2 {
                    let pawn = here(&ride.scene, i, ride.pawn(0)).unwrap();
                    let w = ride.scene.clients[i].world.lock().unwrap();
                    let drawn = drawn_transform(&w, pawn).unwrap().position;
                    let from = drawn.relative_to(stood).length();
                    assert!(
                        from > 35.0,
                        "{latency} ms, client {i}, frame {frame}: {from}"
                    );
                }
            }
        }
        assert!(away);
        assert_eq!((ride.rides(0), ride.owner()), (None, None), "{latency}");
        for i in 0..2 {
            let pawn = here(&ride.scene, i, ride.pawn(0)).unwrap();
            let w = ride.scene.clients[i].world.lock().unwrap();
            assert!(seated(&w, pawn).is_none());
            // A client has a body for everybody but itself.
            assert_eq!(w.get::<Collider>(pawn).is_some(), i == 1);
            assert_eq!(w.get::<RigidBody>(pawn).is_some(), i == 1);
            let mode = w.get::<CharacterMovement>(pawn).unwrap().mode;
            assert_eq!(mode, MovementMode::Walking);
        }
        // It stands beside the car on both sides, and walks on from there.
        ride.server(|w| {
            let at = |e| w.get::<WorldTransform>(e).unwrap().position;
            let beside = at(ride.pawn(0)).relative_to(at(ride.car)).length();
            assert!(beside < 3.0, "{beside}");
            let input = w.get::<VehicleInput>(ride.car).unwrap();
            assert!(input.handbrake && input.throttle == 0.0, "{input:?}");
        });
    }
}

fn both_in(i: usize, t: u64) -> &'static [&'static str] {
    match (i, t) {
        (0, 10..14) | (1, 40..44) => &["use"],
        (_, 100..) => &["slot_1"],
        _ => &[],
    }
}

#[test]
fn a_passenger_rides_along_and_takes_the_wheel_when_it_is_free() {
    let mut ride = Ride::new(2, clean(50.0), riding_along(both_in));
    ride.scene.frames(200);
    assert_eq!((ride.rides(0), ride.rides(1)), (Some(0), Some(1)));
    assert_eq!(ride.owner(), Some(0));
    for i in 0..2 {
        for pawn in 0..2 {
            let off = off_seat(&ride.scene, i, ride.pawn(pawn), ride.car).unwrap();
            assert!(off < 1e-3, "client {i}, pawn {pawn}: {off}");
        }
    }
    let to = |ride: &Ride, rider: usize, seat| {
        let pawn = ride.pawn(rider);
        ride.server(|w| change_seat(w, pawn, seat))
    };
    assert_eq!(to(&ride, 1, 0), Err(MountRefusal::SeatTaken));
    ride.server(|w| bail_out(w, ride.pawn(0)).unwrap());
    ride.scene.frame();
    assert_eq!(to(&ride, 1, 0), Ok(()));
    let quick = ride.speed();
    ride.scene.frames(90);
    assert_eq!((ride.rides(0), ride.rides(1)), (None, Some(0)));
    assert_eq!(ride.owner(), Some(1));
    assert!(ride.speed() > quick, "{} m/s after {quick}", ride.speed());
    for i in 0..2 {
        let vehicle = here(&ride.scene, i, ride.car).unwrap();
        let w = ride.scene.clients[i].world.lock().unwrap();
        assert_eq!(w.get::<Predicted>(vehicle).is_some(), i == 1);
    }
}

#[test]
fn whoever_jumps_out_or_is_thrown_lets_the_car_roll_on() {
    type End = fn(&mut World, Entity, Entity);
    let jumps: End = |w, pawn, _| bail_out(w, pawn).unwrap();
    let thrown: End = |w, _, vehicle| {
        w.send_event(VehicleEvent::Destroyed { vehicle });
    };
    for (what, end) in [("jumps", jumps), ("thrown", thrown)] {
        let mut ride = Ride::new(2, clean(50.0), riding_along(first_only));
        ride.scene.frames(200);
        let (pawn, car) = (ride.pawn(0), ride.car);
        let quick = ride.speed();
        assert!(quick > 8.0);
        ride.server(|w| end(w, pawn, car));
        ride.scene.frames(3);
        assert_eq!((ride.rides(0), ride.owner()), (None, None), "{what}");
        ride.scene.frames(40);
        // Nobody holds the throttle any more, though the player still does.
        let input = ride.server(|w| *w.get::<VehicleInput>(car).unwrap());
        assert_eq!(input, VehicleInput::default(), "{what}");
        assert!(ride.speed() < quick, "{what}");
        for i in 0..2 {
            let e = here(&ride.scene, i, pawn).unwrap();
            let w = ride.scene.clients[i].world.lock().unwrap();
            assert!(seated(&w, e).is_none(), "{what}");
        }
    }
}

/// A player who is gone leaves the wheel: with the pawn, or with nobody to play it.
#[test]
fn a_car_does_not_drive_on_without_its_player() {
    for despawned in [false, true] {
        let mut ride = Ride::new(2, clean(50.0), riding_along(first_only));
        ride.scene.frames(200);
        let (pawn, car) = (ride.pawn(0), ride.car);
        assert_eq!(ride.owner(), Some(0));
        ride.server(|w| {
            if despawned {
                w.despawn(pawn).unwrap();
            } else {
                w.remove::<Owner>(pawn).unwrap();
            }
        });
        let quick = ride.speed();
        ride.scene.frame();
        let input = ride.server(|w| *w.get::<VehicleInput>(car).unwrap());
        assert_eq!(input, VehicleInput::default(), "despawned: {despawned}");
        ride.scene.frames(60);
        assert_eq!(ride.owner(), None, "despawned: {despawned}");
        let input = ride.server(|w| *w.get::<VehicleInput>(car).unwrap());
        assert_eq!(input, VehicleInput::default(), "despawned: {despawned}");
        assert!(ride.speed() < quick);
        let left = ride.server(|w| riders_of(w, car).len());
        assert_eq!(left, usize::from(!despawned));
    }
}

/// The car goes, with its driver in it, and so does a car that is removed under them.
#[test]
fn a_respawn_and_a_car_that_is_gone_put_the_pawn_where_the_server_has_it() {
    for gone in [false, true] {
        let mut ride = Ride::new(2, clean(50.0), riding_along(first_only));
        ride.scene.frames(200);
        let (pawn, car) = (ride.pawn(0), ride.car);
        let far = at(-100.0, 0.0, 60.0);
        ride.server(|w| {
            if gone {
                w.despawn(car).unwrap();
            } else {
                let m = w.get_mut::<CharacterMovement>(pawn).unwrap();
                m.mode = MovementMode::Falling;
                w.remove::<RiderSeat>(pawn).ok();
                w.insert(pawn, WorldTransform::at(far)).unwrap();
            }
        });
        let (stood, _) = doors(0);
        for frame in 0..80 {
            ride.scene.frame();
            for i in 0..2 {
                let e = here(&ride.scene, i, pawn).unwrap();
                let w = ride.scene.clients[i].world.lock().unwrap();
                let drawn = drawn_transform(&w, e).unwrap().position;
                let from = drawn.relative_to(stood).length();
                assert!(from > 8.0, "gone {gone}, client {i}, frame {frame}: {from}");
            }
        }
        for i in 0..2 {
            let e = here(&ride.scene, i, pawn).unwrap();
            let want = ride.server(|w| w.get::<WorldTransform>(pawn).unwrap().position);
            let w = ride.scene.clients[i].world.lock().unwrap();
            let is = w.get::<WorldTransform>(e).unwrap().position;
            assert!(is.relative_to(want).length() < 0.05, "gone {gone}: {is:?}");
            assert!(seated(&w, e).is_none());
        }
        if !gone {
            assert_eq!(ride.owner(), None);
        }
    }
}

/// A car the game gave to a player itself: others ride along, and nobody takes its wheel.
#[test]
fn the_wheel_of_a_car_that_the_game_gave_away_is_not_to_be_had() {
    fn second(i: usize, t: u64) -> &'static [&'static str] {
        match (i, t) {
            (0, 60..64) => &["use"],
            _ => &[],
        }
    }
    let mut ride = Ride::new(2, clean(50.0), riding_along(second));
    own(&ride.scene, 1, ride.car);
    ride.scene.frames(20);
    let (pawn, car) = (ride.pawn(0), ride.car);
    let asked = ride.server(|w| start_mount_on(w, pawn, car, 0));
    assert_eq!(asked, Err(MountRefusal::SeatTaken));
    ride.scene.frames(100);
    let seat = ride.rides(0).unwrap();
    assert_ne!(seat, 0);
    assert_eq!(ride.owner(), Some(1));
    ride.server(|w| bail_out(w, pawn)).unwrap();
    ride.scene.frames(20);
    assert_eq!((ride.rides(0), ride.owner()), (None, Some(1)));
}

#[test]
fn the_host_and_a_bot_take_the_wheel() {
    for host in [true, false] {
        let mut ride = Ride::new(1, clean(50.0), riding_along(|_, _| &[]));
        let (pawn, car) = (ride.pawn(0), ride.car);
        ride.server(|w| {
            w.remove::<Owner>(pawn).unwrap();
            if host {
                w.insert(pawn, HostOwned).unwrap();
            }
        });
        ride.scene.frames(5);
        ride.server(|w| start_mount_on(w, pawn, car, 0)).unwrap();
        ride.scene.frames(5);
        let still = ride.server(|w| *w.get::<NetPawn>(pawn).unwrap());
        assert_eq!(ride.server(|w| w.get::<HostOwned>(car).is_some()), host);
        for _ in 0..90 {
            if !host {
                ride.server(|w| w.get_mut::<VehicleInput>(car).unwrap().throttle = 1.0);
            }
            ride.scene.frame();
        }
        assert!(host || ride.speed() > 5.0);
        // Nothing of the pawn is sent while it rides.
        assert_eq!(ride.server(|w| *w.get::<NetPawn>(pawn).unwrap()), still);
        let off = off_seat(&ride.scene, 0, pawn, car).unwrap();
        assert!(off < 1e-3, "host {host}: {off}");
        ride.server(|w| bail_out(w, pawn)).unwrap();
        ride.scene.frames(5);
        assert!(ride.server(|w| w.get::<HostOwned>(car).is_none()));
    }
}

/// A player's view is from their seat's camera, at the seat's distance and not the pawn's own.
#[test]
fn a_player_in_a_car_is_sent_what_is_near_the_car() {
    let mut ride = Ride::new(1, clean(50.0), riding_along(in_and_off));
    let kind = NetViewKind::ThirdPerson {
        follow_distance_m: 2.0,
    };
    ride.server(|w| w.insert(ride.pawn(0), kind)).unwrap();
    ride.scene.frames(200);
    let conn = ride.scene.conn(0).unwrap();
    ride.server(|w| {
        let view = w.resource::<NetViews>().unwrap().view(conn).unwrap();
        let (pivot, _, distance) = seat_view(w, ride.pawn(0)).unwrap();
        let away = view.position.relative_to(pivot).length();
        assert!(distance.unwrap() > 4.0);
        assert!((away - distance.unwrap()).abs() < 0.5, "{away}");
    });
}

struct Wreck(Option<Entity>);

impl Resource for Wreck {}

/// A game that takes the wreck away in the tick it is wrecked: its driver falls out of it, and
/// walks on.
#[test]
fn a_car_that_goes_in_the_tick_drops_its_driver() {
    fn gets_in_and_walks(i: usize, t: u64) -> &'static [&'static str] {
        match t {
            _ if i == 1 => &[],
            10..14 => &["use"],
            200.. => &["move_forward"],
            _ => &[],
        }
    }
    let setup = Setup {
        server: |world, reg, pawns| {
            open_car(world, reg, pawns);
            world.insert_resource(Wreck(None));
            world.add_system_after(
                PUBLISH_VEHICLES,
                SystemDesc {
                    name: "test.wreck",
                    reads: &[],
                    writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
                },
                |world: &mut World| {
                    let wreck = world.resource_mut::<Wreck>().and_then(|w| w.0.take());
                    if let Some(wreck) = wreck {
                        world.despawn(wreck).unwrap();
                    }
                },
            );
            let order = [PUBLISH_VEHICLES, "test.wreck", PLACE_RIDERS];
            world.chain(ScheduleLabel::Tick, &order);
        },
        ..riding_along(gets_in_and_walks)
    };
    let mut ride = Ride::new(2, clean(50.0), setup);
    ride.scene.frames(100);
    assert_eq!(ride.rides(0), Some(0));
    let (pawn, car) = (ride.pawn(0), ride.car);
    ride.server(|w| w.resource_mut::<Wreck>().unwrap().0 = Some(car));
    ride.scene.frames(60);
    let place = |ride: &Ride| ride.server(|w| w.get::<WorldTransform>(pawn).unwrap().position);
    let from = place(&ride);
    assert!(from.relative_to(at(30.0, 0.0, 0.0)).length() < 4.0);
    ride.scene.frames(120);
    let mode = ride.server(|w| w.get::<CharacterMovement>(pawn).unwrap().mode);
    assert_eq!(mode, MovementMode::Walking);
    assert!(place(&ride).relative_to(from).length() > 2.0);
    for i in 0..2 {
        let e = here(&ride.scene, i, pawn).unwrap();
        let w = ride.scene.clients[i].world.lock().unwrap();
        assert!(seated(&w, e).is_none());
    }
}

/// A car made for a player, with the player put in it, all at once.
#[test]
fn a_player_sits_in_a_car_from_the_moment_it_is_made() {
    let mut ride = Ride::new(2, clean(50.0), riding_along(|_, _| &[]));
    let pawn = ride.pawn(0);
    ride.car = ride.server(|w| {
        let class = w.get::<NetReplicate>(ride.car).unwrap().class;
        let car = spawn_vehicle(w, &VehicleSpawn::at(CAR, at(40.0, RIDE_M, 0.0))).unwrap();
        w.insert(car, seats_of(&cars::car(), &SeatFit::default()))
            .unwrap();
        make_networked_vehicle(w, car, class).unwrap();
        start_mount_on(w, pawn, car, 0).unwrap();
        car
    });
    for _ in 0..40 {
        ride.scene.frame();
        assert_eq!(ride.rides(0), Some(0));
    }
    let stood = ride.server(|w| w.get::<NetPawn>(pawn).unwrap().feet());
    assert!(stood.relative_to(doors(0).0).length() < 0.1);
    assert_eq!(ride.owner(), Some(0));
    assert!(off_seat(&ride.scene, 1, pawn, ride.car).unwrap() < 1e-3);
}

/// Out of a car that was made in the same moment, before the network has a name for it.
#[test]
fn who_leaves_a_car_without_a_name_walks_on() {
    fn walks(_: usize, t: u64) -> &'static [&'static str] {
        match t {
            60.. => &["move_back"],
            _ => &[],
        }
    }
    for gone in [false, true] {
        let mut ride = Ride::new(1, clean(50.0), riding_along(walks));
        let pawn = ride.pawn(0);
        ride.server(|w| {
            let class = w.get::<NetReplicate>(ride.car).unwrap().class;
            let spawn = VehicleSpawn::at(CAR, at(40.0, RIDE_M, 0.0));
            let car = spawn_vehicle(w, &spawn).unwrap();
            w.insert(car, seats_of(&cars::car(), &SeatFit::default()))
                .unwrap();
            make_networked_vehicle(w, car, class).unwrap();
            start_mount_on(w, pawn, car, 0).unwrap();
            // The tick's systems, without the network's sending after them.
            w.run_schedule();
            assert!(w.get::<NetId>(car).is_none());
            assert_eq!(w.get::<NetSeat>(pawn).unwrap().seat(), None);
            assert_eq!(seated(w, pawn), Some((car, 0)));
            if gone {
                w.despawn(car).unwrap();
            } else {
                bail_out(w, pawn).unwrap();
            }
        });
        let place = |ride: &Ride| ride.server(|w| w.get::<WorldTransform>(pawn).unwrap().position);
        ride.scene.frames(40);
        let from = place(&ride);
        assert!(from.relative_to(at(40.0, 0.0, 0.0)).length() < 4.0);
        ride.scene.frames(100);
        let mode = ride.server(|w| w.get::<CharacterMovement>(pawn).unwrap().mode);
        assert_eq!(mode, MovementMode::Walking, "gone: {gone}");
        let walked = place(&ride).relative_to(from).length();
        assert!(walked > 1.0, "gone: {gone}, {walked} m");
    }
}

/// The wheel given and taken back before the vehicle was ever driven leaves nothing behind: a
/// later driver who goes leaves the input at rest.
#[test]
fn a_wheel_that_was_hardly_taken_leaves_no_mark() {
    let mut ride = Ride::new(1, clean(0.0), riding_along(|_, _| &["slot_1"]));
    let (pawn, car) = (ride.pawn(0), ride.car);
    // In late in one tick, and out before the next: no hand-over in between.
    ride.server(|w| request_use(w, pawn, car));
    ride.scene.frame();
    assert_eq!(ride.owner(), Some(0));
    ride.server(|w| bail_out(w, pawn)).unwrap();
    ride.scene.frame();
    assert_eq!(ride.owner(), None);
    own(&ride.scene, 0, car);
    ride.scene.frames(60);
    assert!(ride.speed() > 3.0);
    ride.server(|w| w.remove::<Owner>(car)).unwrap();
    ride.scene.frame();
    let input = ride.server(|w| *w.get::<VehicleInput>(car).unwrap());
    assert_eq!(input, VehicleInput::default());
}
