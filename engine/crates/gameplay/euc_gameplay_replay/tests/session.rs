//! GAME-79: a race in a game with no network, recorded and watched.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

mod scene;
#[path = "../../euc_gameplay_net/tests/common/session.rs"]
mod session;

use euc_ecs::{Entity, SystemDesc};
use euc_gameplay::{start_mount_on, Mountable, Riding};
use euc_gameplay_net::{NetPawn, NetSeat, SESSION_RECORD};
use euc_math::{Vec3, WorldPos};
use euc_narrative::challenge::{
    ActiveChallenge, ChallengeRun, ChallengeSource, GateOrder, GateShape, GateSource, GridSlot,
    RacerStatus, RunPhase, Scoring, WinCondition, CHALLENGE_VERSION,
};
use euc_narrative::race::{add_race_systems, reset_racer, start_race, RaceRules};
use euc_netcode::NetTeleport;
use euc_physics::{drawn_transform, WorldTransform, SYNC_OUT};
use euc_reflect::LocKey;
use euc_replication::NetId;
use scene::cars::*;
use scene::*;
// Where `session` looks for them.
use scene::{cars, common};
use session::*;

const CARS: usize = 8;
const RACE: u64 = 720;
const GRID_Z: f64 = 150.0;
/// When a racer asks to be put back.
const RESET: u64 = 500;

/// By tick: where each car stood, and its driver on its seat.
type Places = Vec<Vec<(WorldPos, WorldPos)>>;

/// A seat's place on a car.
fn seat(car: WorldTransform, offset: Vec3) -> WorldPos {
    car.position.offset(car.rotation.rotate(offset))
}

/// A long straight, and a grid as wide as the cars stand.
fn course() -> ChallengeRun {
    let gate = |i: usize| GateSource {
        position: [0.0, FLOOR_Y + 2.0, GRID_Z - 30.0 * (i + 1) as f64],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 100.0,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    };
    let slot = |i: usize| GridSlot {
        position: [6.0 * i as f64 - 20.0, FLOOR_Y, GRID_Z],
        yaw_deg: 0.0,
    };
    let source = ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.race".into(),
        title: LocKey(9),
        order: GateOrder::Sequential,
        laps: 1,
        gates: (0..12).map(gate).collect(),
        grid: (0..CARS).map(slot).collect(),
        countdown_s: 1.0,
        time_limit_s: None,
        leash: None,
        win: WinCondition::Finish,
        tiers: Vec::new(),
        rewards: Vec::new(),
        on_win: None,
        on_lose: None,
        scoring: Scoring::Time,
        pickups: Vec::new(),
    };
    let challenge = Arc::new(source.cook().unwrap());
    ChallengeRun::new(challenge, CARS as u16, 0, common::HZ).unwrap()
}

fn race() -> (Vec<u8>, Places) {
    let mut session = Session::new(Kind::Recordable);
    session.world(add_race_systems);
    let cars: Vec<Entity> = (0..CARS)
        .map(|i| session.car(at(6.0 * i as f64 - 20.0, RIDE_M, GRID_Z), 0.0))
        .collect();
    let drivers: Vec<Entity> = (0..CARS)
        .map(|i| {
            session
                .player(at(6.0 * i as f64 - 21.6, 0.0, GRID_Z), 0.0)
                .1
        })
        .collect();
    session.tick();
    session.world(|w| {
        for (car, driver) in cars.iter().zip(&drivers) {
            start_mount_on(w, *driver, *car, 0).unwrap();
        }
    });
    session.ticks(5);
    // From the grid, before "go".
    session.world(|w| start_race(w, course(), &drivers, &RaceRules::default()).unwrap());
    let file = session.record(120);
    let mut places: Places = Vec::new();
    for t in 0..RACE {
        session.world(|w| {
            if t == RESET {
                reset_racer(w, 3).unwrap();
            }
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
    session.world(|w| {
        let run = &w.resource::<ActiveChallenge>().unwrap().run;
        assert_eq!(run.phase(), RunPhase::Running);
        for slot in 0..CARS as u16 {
            assert_eq!(run.status(slot), Some(RacerStatus::Racing), "{slot}");
        }
    });
    let back = |t: u64| places[t as usize][3].0 .0.z - places[t as usize - 1][3].0 .0.z;
    assert!(back(RESET) > 2.0, "put back to its gate: {}", back(RESET));
    assert!(back(30).abs() < 0.01, "nobody moves before \"go\"");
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
        for (i, ((id, (_, driver)), want)) in all.enumerate() {
            let car = watch.entity(*id).unwrap();
            let sits = w.get::<NetSeat>(*driver).unwrap().seat();
            assert_eq!(sits, Some((*id, 0)), "{what}, tick {tick}, {i}");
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
        first,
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
    watch.go(first);
    check(&watch, &places, first, "the first tick");
    while !watch.viewer.ended() {
        watch.viewer.step(1);
        watch.frame();
        check(&watch, &places, first, "playing");
    }
    assert_eq!(watch.viewer.tick(), last);
}

/// A wreck that a system of the game despawns under its driver, after `gameplay.riders`.
#[test]
fn a_vehicle_that_goes_under_its_driver_leaves_it_there() {
    // In a tick between keyframes, and in a keyframe's.
    for goes in [u64::from(CHUNK) + 50, 2 * u64::from(CHUNK)] {
        let mut session = Session::new(Kind::Recordable);
        let car = session.car(at(30.0, RIDE_M, GRID_Z), 0.0);
        let (_, driver) = session.player(at(28.4, 0.0, GRID_Z), 0.0);
        let wreck = Arc::new(AtomicBool::new(false));
        session.world(|w| {
            let desc = SystemDesc {
                name: "test.wreck",
                reads: &[],
                writes: &[],
            };
            let wreck = Arc::clone(&wreck);
            w.add_system_between(SYNC_OUT, SESSION_RECORD, desc, move |w| {
                if wreck.swap(false, Ordering::Relaxed) {
                    w.despawn(car).unwrap();
                }
            });
            start_mount_on(w, driver, car, 0).unwrap();
        });
        session.ticks(5);
        let file = session.record(CHUNK);
        let mut places = Vec::new();
        for t in 0..goes + 30 {
            session.world(|w| drive_car(w, car, 1.0, 0.0, 0.0));
            wreck.store(t == goes, Ordering::Relaxed);
            let before = session.world(|w| w.get::<NetTeleport>(driver).unwrap().seq);
            session.tick();
            let after = session.world(|w| w.get::<NetTeleport>(driver).unwrap().seq);
            assert_eq!(after != before, t == goes, "a cut in tick {t}");
            places.push(session.place(driver).position);
        }
        let there = places[goes as usize];
        let far = there.relative_to(places[0]).length();
        assert!(far > 10.0, "it drove: {far}");
        let mut watch = Watching::playing(watch(session.finish(file), nothing));
        let first = watch.viewer.first_tick();
        let shows = |watch: &Watching, sits: bool, what: &str| {
            let t = watch.viewer.tick() - first;
            watch.world(|w| {
                let pawns: Vec<Entity> = w
                    .query::<(Entity, &NetPawn)>()
                    .iter(w)
                    .map(|p| p.0)
                    .collect();
                let [pawn] = pawns[..] else {
                    panic!("{what}: {pawns:?}")
                };
                let seat = w.get::<NetSeat>(pawn).unwrap().seat();
                assert_eq!(seat.is_some(), sits, "{what}, tick {t}");
                let is = drawn_transform(w, pawn).unwrap().position;
                let off = is.relative_to(places[t as usize]).length();
                assert!(off < 1.0, "{what}, tick {t}: {off} m");
            });
        };
        watch.viewer.pause();
        for (t, sits) in [(goes, false), (goes - 1, true), (goes + 5, false)] {
            watch.go(first + t);
            shows(&watch, sits, "a seek");
        }
        watch.go(first + goes - 3);
        for t in goes - 2..goes + 10 {
            watch.viewer.step(1);
            watch.frame();
            assert_eq!(watch.viewer.tick(), first + t);
            shows(&watch, t < goes, "playing");
        }
    }
}
