//! GAME-79: a race in a game with no network, recorded and watched.

mod scene;
#[path = "../../euc_gameplay_net/tests/common/session.rs"]
mod session;

use euc_ecs::Entity;
use euc_gameplay::{start_mount_on, Mountable, Riding};
use euc_gameplay_net::NetPawn;
use euc_math::{Vec3, WorldPos};
use euc_physics::{drawn_transform, WorldTransform};
use euc_replication::NetId;
use scene::cars::*;
use scene::*;
// Where `session` looks for them.
use scene::{cars, common};
use session::*;

const CARS: usize = 8;
const RACE: u64 = 720;

/// By tick: where each car stood, and its driver on its seat.
type Places = Vec<Vec<(WorldPos, WorldPos)>>;

/// A seat's place on a car.
fn seat(car: WorldTransform, offset: Vec3) -> WorldPos {
    car.position.offset(car.rotation.rotate(offset))
}

fn race() -> (Vec<u8>, Places) {
    let mut session = Session::new(Kind::Recordable);
    let cars: Vec<Entity> = (0..CARS)
        .map(|i| session.car(at(6.0 * i as f64 - 20.0, RIDE_M, 150.0), 0.0))
        .collect();
    let drivers: Vec<Entity> = (0..CARS)
        .map(|i| session.player(at(6.0 * i as f64 - 21.6, 0.0, 150.0), 0.0).1)
        .collect();
    session.tick();
    session.world(|w| {
        for (car, driver) in cars.iter().zip(&drivers) {
            start_mount_on(w, *driver, *car, 0).unwrap();
        }
    });
    session.ticks(5);
    let file = session.record(120);
    let mut places = Vec::new();
    for t in 0..RACE {
        session.world(|w| {
            for (i, car) in cars.iter().enumerate() {
                let bend = ((t as f32) * 0.02 + i as f32).sin() * 0.15;
                let throttle = 0.6 + 0.05 * i as f32;
                drive_car(w, *car, throttle, 0.0, bend);
            }
        });
        session.tick();
        places.push(session.world(|w| {
            let one = |(car, driver): (&Entity, &Entity)| {
                let at = *w.get::<WorldTransform>(*car).unwrap();
                let riding = w.get::<Riding>(*driver).unwrap();
                let on = &w.get::<Mountable>(*car).unwrap().seats[usize::from(riding.seat)];
                (at.position, seat(at, on.offset.translation))
            };
            cars.iter().zip(&drivers).map(one).collect()
        }));
    }
    (session.finish(file), places)
}

/// Every car and driver within a centimetre of where the game had it, at the tick that is shown.
fn check(watch: &Watching, places: &Places, first: u64, what: &str) {
    let tick = watch.viewer.tick();
    let want = &places[(tick - first) as usize];
    let ids = watch.cars();
    assert_eq!(ids.len(), CARS, "{what}, tick {tick}");
    watch.world(|w| {
        let mut pawns: Vec<(NetId, Entity)> = w
            .query::<(Entity, &NetId, &NetPawn)>()
            .iter(w)
            .map(|(e, id, _)| (*id, e))
            .collect();
        pawns.sort_unstable_by_key(|(id, _)| id.0);
        let all = ids.iter().zip(&pawns).zip(want);
        for (i, ((car, (_, driver)), want)) in all.enumerate() {
            let car = watch.entity(*car).unwrap();
            for (e, want) in [(car, want.0), (*driver, want.1)] {
                let is = drawn_transform(w, e).unwrap().position;
                let off = is.relative_to(want).length();
                assert!(off < 0.01, "{what}, tick {tick}, {i}: {off} m");
            }
        }
    });
}

#[test]
fn a_race_without_a_network_can_be_watched() {
    let (file, places) = race();
    println!("{} bytes for {RACE} ticks", file.len());
    let far = places[RACE as usize - 1][7]
        .0
        .relative_to(places[0][7].0)
        .length();
    assert!(far > 80.0, "they race: {far}");
    let mut watch = Watching::playing(watch(file, nothing));
    let (first, last) = (watch.viewer.first_tick(), watch.viewer.last_tick());
    assert_eq!(last - first + 1, RACE);
    let k = u64::from(CHUNK);
    for tick in [
        first + 4 * k + 17,
        first + k,
        last,
        first + 9,
        first + 3 * k - 1,
    ] {
        watch.viewer.pause();
        watch.go(tick);
        assert_eq!(watch.viewer.tick(), tick);
        check(&watch, &places, first, "a seek");
    }
    watch.go(first + 2);
    while !watch.viewer.ended() {
        watch.viewer.step(1);
        watch.frame();
        check(&watch, &places, first, "playing");
    }
    assert_eq!(watch.viewer.tick(), last);
}
