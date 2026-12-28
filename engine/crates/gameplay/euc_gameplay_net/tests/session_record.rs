//! GAME-79: a game with no network is recorded, and plays as it would without.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/session.rs"]
mod session;

use std::fmt::Write as _;

use cars::*;
use common::*;
use euc_animation::RootMotionDelta;
use euc_ecs::{Component, Entity, World};
use euc_gameplay::*;
use euc_gameplay_net::*;
use euc_kernel::FramePhase;
use euc_math::{Vec3, WorldPos};
use euc_netcode::NetTeleport;
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, Velocity, WorldTransform,
};
use euc_replication::{NetId, Recording, ReplicationRegistryBuilder};
use euc_vehicles::{place_vehicle, VehicleDamage, VehiclePlace, VehicleTelemetry, VehiclesPlugin};
use session::*;

const TICKS: u64 = 1_200;

/// A play with each thing in it that a server's side changes.
struct Play {
    session: Session,
    /// Controller and pawn: a driver, a passenger, one that root motion moves, one that respawns,
    /// one that is never recorded and one that is for a while.
    players: Vec<(Entity, Entity)>,
    car: Entity,
    /// As the last two pawns.
    others: [Entity; 2],
    late: Option<Entity>,
    crashed: bool,
}

const FROM: u64 = 200;
const UNTIL: u64 = 400;
const COMES: u64 = 820;
const GOES: u64 = 1_050;

impl Play {
    fn new(kind: Kind) -> Self {
        let session = Session::new(kind);
        session.world(|w| {
            slab(w, at(30.0, 2.0, -30.0), Vec3::new(10.0, 3.0, 1.0));
        });
        // In turn with the recorded ones, so that a list of either has gaps.
        let unseen = session.unnamed_player(at(-30.0, 0.0, 0.0), 0.0);
        let crowd = session.unnamed_car(at(80.0, RIDE_M, 0.0), 0.0);
        let car = session.car(at(30.0, RIDE_M, 0.0), 0.0);
        let mut players = [
            at(28.4, 0.0, 0.0),
            at(31.6, 0.0, 0.0),
            at(-10.0, 0.0, 0.0),
            at(-20.0, 0.0, 0.0),
        ]
        .map(|feet| session.player(feet, 0.0))
        .to_vec();
        let awhile = session.unnamed_player(at(-32.0, 0.0, 0.0), 0.0);
        let others = [crowd, session.unnamed_car(at(86.0, RIDE_M, 0.0), 0.0)];
        players.extend([unseen, awhile]);
        if kind == Kind::Server {
            session.name_pawn(unseen.1);
            session.name_pawn(awhile.1);
            others.iter().for_each(|car| session.name_car(*car));
        }
        session.world(|w| {
            for (_, pawn) in &players {
                w.insert(*pawn, SprintStamina::full(StaminaParams::default()))
                    .unwrap();
            }
            let rig = w.spawn();
            let follows = camera::CameraRig {
                target: Some(players[3].1),
                ..Default::default()
            };
            w.insert(rig, follows).unwrap();
        });
        Self {
            session,
            players,
            car,
            others,
            late: None,
            crashed: false,
        }
    }

    fn tick(&mut self, t: u64) {
        let pawn = |i: usize| self.players[i].1;
        if t == COMES {
            self.late = Some(self.session.car(at(50.0, RIDE_M, 0.0), 0.0));
        }
        if self.session.kind == Kind::Recordable && t == FROM {
            self.session.name_pawn(pawn(5));
            self.session.name_car(self.others[1]);
        }
        let (car, late) = (self.car, self.late);
        self.session.world(|w| {
            if t == UNTIL && self.session.kind == Kind::Recordable {
                stop_recording(w, pawn(5));
                stop_recording(w, self.others[1]);
            }
            match t {
                30 => drop(start_mount_on(w, pawn(0), car, 0).unwrap()),
                40 => drop(start_mount_on(w, pawn(1), car, 1).unwrap()),
                600 => request_dismount(w, pawn(1), None).unwrap(),
                620 => change_seat(w, pawn(0), 1).unwrap(),
                650 => request_dismount(w, pawn(0), None).unwrap(),
                700 => w.insert(pawn(3), RespawnRequest).map(drop).unwrap(),
                720 => {
                    let mut params = w.get::<MovementParams>(pawn(3)).unwrap().clone();
                    params.radius *= 0.8;
                    params.walk_speed *= 1.5;
                    w.insert(pawn(3), params).unwrap();
                }
                850 => drop(start_mount_on(w, pawn(1), late.unwrap(), 0).unwrap()),
                GOES => w.despawn(late.unwrap()).unwrap(),
                _ => {}
            }
            match t {
                60..300 => drive_car(w, car, 1.0, 0.0, 0.0),
                300..590 => drive_car(w, car, 0.0, 1.0, 0.0),
                _ => {}
            }
            if (900..GOES).contains(&t) {
                drive_car(w, late.unwrap(), 0.6, 0.0, 0.3);
            }
            for other in self.others {
                drive_car(w, other, 0.4, 0.0, 0.2);
            }
            // A step that its animation takes.
            if t % 40 < 20 {
                let delta = RootMotionDelta {
                    translation_m: [0.0, 0.0, -0.02],
                    yaw_rad: 0.01,
                };
                w.insert(pawn(2), delta).unwrap();
            }
            walk(w, self.players[3].0, 0.5, 1.0);
            // Into each other.
            walk(w, self.players[4].0, 1.6 + t as f32 * 0.01, 1.0);
            walk(w, self.players[5].0, -1.6 - t as f32 * 0.01, 1.0);
        });
        let before = self.speed();
        self.session.tick();
        self.crashed |= before - self.speed() > 5.0;
    }

    fn speed(&self) -> f32 {
        self.session
            .world(|w| w.get::<Velocity>(self.car).unwrap().linear.length())
    }

    /// What the game has: every component that its world can write down, by name, without what is
    /// registered with replication; those that it cannot; and physics' own state.
    fn state(&self) -> Vec<(String, String)> {
        let text = self.session.world(|w| w.snapshot_ron().unwrap());
        let mut parts = text.split("(type_name:\"");
        let entities = parts.next().unwrap().to_string();
        let mut out = vec![("entities".to_string(), entities)];
        for part in parts {
            let (name, rows) = part.split_once('"').unwrap();
            if !self.session.registry.components().any(|c| c.name == name) {
                out.push((name.to_string(), rows.to_string()));
            }
        }
        self.session.world(|w| {
            let mut rest = String::new();
            let mut all: Vec<Entity> = w.query::<Entity>().iter(w).collect();
            all.sort_unstable_by_key(|e| e.to_bits());
            for e in all {
                line::<RootMotionDelta>(&mut rest, w, e);
                line::<euc_animation::RiderSeat>(&mut rest, w, e);
                line::<SprintStamina>(&mut rest, w, e);
                line::<ExternalStep>(&mut rest, w, e);
                line::<NetworkedSeats>(&mut rest, w, e);
                line::<VehicleDamage>(&mut rest, w, e);
                line::<VehicleTelemetry>(&mut rest, w, e);
            }
            let viewer = w.resource::<euc_animation::AnimLodViewer>().map(|v| v.0);
            writeln!(rest, "{viewer:?}").unwrap();
            let hash = w.resource::<PhysicsWorld>().unwrap().state_hash();
            writeln!(rest, "{hash}").unwrap();
            out.push(("the rest".to_string(), rest));
        });
        out
    }

    /// What a server's side puts on or takes away: its hulls are for shots, its seats are its own,
    /// a camera is nobody's.
    fn is_a_servers(&self) -> [bool; 3] {
        self.session.world(|w| {
            [
                w.get::<Collider>(self.car).unwrap().hit_relevant,
                w.get::<NetworkedSeats>(self.car).is_some(),
                w.resource::<CameraLodViewer>().is_none()
                    && w.resource::<euc_animation::AnimLodViewer>().is_none(),
            ]
        })
    }
}

fn line<T: Component + std::fmt::Debug>(out: &mut String, w: &World, e: Entity) {
    if let Some(value) = w.get::<T>(e) {
        writeln!(out, "{e:?} {value:?}").unwrap();
    }
}

#[test]
fn a_game_plays_the_same_while_it_is_recorded() {
    let mut bare = Play::new(Kind::Bare);
    let mut recorded = Play::new(Kind::Recordable);
    let mut server = Play::new(Kind::Server);
    let order = |play: &Play| {
        play.session
            .world(|w| w.planned_order(euc_ecs::ScheduleLabel::Tick))
    };
    let mut with = order(&recorded);
    assert!(with.contains(&SESSION_RECORD));
    with.retain(|name| *name != SESSION_RECORD);
    assert_eq!(with, order(&bare), "no system comes, goes or moves");

    let file = recorded.session.record(120);
    // The tick from which a server's side has each of its things, and its pawn stands elsewhere.
    let mut differs = [None; 4];
    for t in 0..TICKS {
        bare.tick(t);
        recorded.tick(t);
        server.tick(t);
        let (a, b) = (bare.state(), recorded.state());
        assert_eq!(a.len(), b.len(), "tick {t}");
        for ((name, a), (other, b)) in a.iter().zip(&b) {
            assert_eq!(name, other);
            assert!(a == b, "tick {t}, {name}:\n{a}\n{b}");
        }
        for play in [&bare, &recorded] {
            assert_eq!(play.is_a_servers(), [false; 3], "tick {t}");
        }
        let away = {
            let [a, b] = [&bare, &server].map(|p| p.session.place(p.players[2].1).position);
            a.relative_to(b).length() > 0.05
        };
        let has = server.is_a_servers();
        for (i, now) in has.into_iter().chain([away]).enumerate() {
            if now {
                differs[i].get_or_insert(t);
            }
        }
        let on = |i: usize| {
            let pawn = bare.players[i].1;
            bare.session.world(|w| seat_of(w, pawn).is_some())
        };
        match t {
            0 => {
                let names: Vec<&str> = a.iter().map(|(name, _)| name.as_str()).collect();
                for name in ["ControllerInput", "PawnEye", "CameraRig", "RespawnPoint"] {
                    let name = format!("euc_gameplay::{name}");
                    assert!(names.contains(&name.as_str()), "{name} is compared");
                }
            }
            100 => assert!(on(0) && on(1), "both sit"),
            700 => assert!(!on(0) && !on(1), "both are out"),
            1_000 => assert!(on(1), "in the second car"),
            1_100 => assert!(!on(1), "it is gone"),
            _ => {}
        }
    }
    assert!(bare.crashed, "the car hit the wall");
    let damaged = |w: &mut World| w.get::<VehicleDamage>(bare.car).cloned();
    let fresh = Session::new(Kind::Bare);
    let new = fresh.car(at(30.0, RIDE_M, 0.0), 0.0);
    assert_ne!(
        format!("{:?}", bare.session.world(damaged)),
        format!(
            "{:?}",
            fresh.world(|w| w.get::<VehicleDamage>(new).cloned())
        ),
        "and it shows"
    );
    println!("a server's hulls, seats, camera and root motion differ from {differs:?}");
    assert!(
        differs.iter().all(Option::is_some),
        "the control plays the same: {differs:?}"
    );
    assert!(!recorded.session.finish(file).is_empty());
}

/// The file has each tick once, whatever a frame runs.
#[test]
fn every_tick_is_in_the_file() {
    let mut session = Session::new(Kind::Recordable);
    let car = session.car(at(30.0, RIDE_M, 0.0), 20.0);
    let places = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (seen, world) = (places.clone(), session.world.clone());
    session.app.frame_loop_mut().add_phase_callback(
        FramePhase::Tick,
        10,
        "test.places",
        move |ctx| {
            let w = world.lock().unwrap();
            let at = w.get::<WorldTransform>(car).unwrap().position;
            seen.lock().unwrap().push((ctx.tick.0, at));
        },
    );
    let file = session.record(30);
    // 30 frames a second, and then a slow one of four ticks.
    for _ in 0..40 {
        session.app.step_frames(1, 2.0 / f64::from(HZ));
    }
    let before = places.lock().unwrap().len();
    session.app.step_frames(1, 4.0 / f64::from(HZ));
    let places = places.lock().unwrap().clone();
    assert!(places.len() - before >= 3, "{}", places.len() - before);
    let file = session.finish(file);

    let mut play = watch(file, nothing);
    let (first, last) = {
        let mut player = play.player.lock().unwrap();
        let reader = player.reader_mut().unwrap();
        (reader.header().start_tick, reader.last_tick())
    };
    assert_eq!(
        (first, last),
        (places[0].0, Some(places[places.len() - 1].0))
    );
    for (tick, at) in &places {
        play.app.step_ticks(1);
        assert_eq!(play.player.lock().unwrap().tick(), Some(*tick));
        let mut w = play.world.lock().unwrap();
        let car = vehicles(&mut w)[0];
        let is = w.get::<NetVehicle>(car).unwrap().position();
        assert!(is.relative_to(*at).length() < 0.005, "tick {tick}");
    }
    play.app.step_ticks(1);
    assert!(play.player.lock().unwrap().ended());
}

fn seq(session: &Session, e: Entity) -> u8 {
    session.world(|w| w.get::<NetTeleport>(e).unwrap().seq)
}

#[test]
fn jumps_are_cut() {
    for drawn in [false, true] {
        let mut session = Session::with(Kind::Recordable, drawn, nothing);
        let fast = session.car(at(30.0, RIDE_M, 200.0), 60.0);
        let placed = session.car(at(50.0, RIDE_M, 0.0), 0.0);
        let (_, respawns) = session.player(at(-10.0, 0.0, 0.0), 0.0);
        let (walks, puts) = session.player(at(-20.0, 0.0, 0.0), 0.0);
        let (_, sits) = session.player(at(48.4, 0.0, 0.0), 0.0);
        session
            .world(|w| start_mount_on(w, sits, placed, 0))
            .unwrap();
        session.ticks(5);
        let file = session.record(60);
        for t in 0..240 {
            session.world(|w| {
                drive_car(w, fast, 1.0, 0.0, 0.0);
                walk(w, walks, 1.0, 1.0);
                match t {
                    60 => {
                        w.insert(
                            respawns,
                            RespawnPoint {
                                position: at(-10.0, 0.0, 40.0),
                                yaw: 0.0,
                                checkpoint: None,
                            },
                        )
                        .unwrap();
                        w.insert(respawns, RespawnRequest).unwrap();
                    }
                    100 => {
                        let place = VehiclePlace {
                            vehicle: placed,
                            at: at(80.0, 0.0, 30.0),
                            yaw: 1.0,
                        };
                        place_vehicle(w, place).unwrap();
                    }
                    140 => place_pawn(w, puts, at(-40.0, 0.0, 9.0), 0.0),
                    // Near enough to have walked: only what draws it says otherwise.
                    180 => {
                        let by = Vec3::new(1.0, 0.0, 0.0);
                        let near = w.get::<WorldTransform>(puts).unwrap().position.offset(by);
                        place_pawn(w, puts, near, 0.0);
                    }
                    _ => {}
                }
            });
            let before = [fast, placed, respawns, puts, sits].map(|e| seq(&session, e));
            session.tick();
            let after = [fast, placed, respawns, puts, sits].map(|e| seq(&session, e));
            let cut = std::array::from_fn(|i| after[i].wrapping_sub(before[i]));
            let want = match t {
                60 => [0, 0, 1, 0, 0],
                // Whoever sits in it goes with it.
                100 => [0, 1, 0, 0, 0],
                140 => [0, 0, 0, 1, 0],
                180 => [0, 0, 0, u8::from(drawn), 0],
                _ => [0; 5],
            };
            assert_eq!(cut, want, "drawn {drawn}, tick {t}");
        }
        assert!(session.world(|w| seat_of(w, sits).is_some()));
        let speed = session.world(|w| w.get::<Velocity>(fast).unwrap().linear.length());
        assert!(speed > 40.0, "{speed}");
        session.finish(file);
    }
}

/// Who sits where in the world that watches, by the pawn's place in the list.
fn seats(play: &Playback) -> Vec<Option<u8>> {
    let mut w = play.world.lock().unwrap();
    let mut pawns: Vec<(NetId, Entity)> = w
        .query::<(Entity, &NetId, &NetPawn)>()
        .iter(&w)
        .map(|(e, id, _)| (*id, e))
        .collect();
    pawns.sort_unstable_by_key(|(id, _)| id.0);
    pawns
        .iter()
        .map(|(_, e)| w.get::<NetSeat>(*e).unwrap().seat().map(|(_, seat)| seat))
        .collect()
}

#[test]
fn getting_in_and_out_is_seen() {
    let mut session = Session::with(Kind::Recordable, true, nothing);
    let car = session.car(at(30.0, RIDE_M, 0.0), 0.0);
    let (_, driver) = session.player(at(28.4, 0.0, 0.0), 0.0);
    let (_, other) = session.player(at(31.6, 0.0, 0.0), 0.0);
    let (_, late) = session.player(at(44.0, 0.0, 0.0), 0.0);
    let file = session.record(60);
    let mut new = None;
    let mut game = Vec::new();
    for t in 0..240 {
        if t == 150 {
            new = Some(session.car(at(50.0, RIDE_M, 0.0), 0.0));
        }
        session.world(|w| match t {
            20 => drop(start_mount_on(w, driver, car, 0).unwrap()),
            30 => drop(start_mount_on(w, other, car, 1).unwrap()),
            70 => request_dismount(w, driver, None).unwrap(),
            90 => change_seat(w, other, 0).unwrap(),
            110 => request_dismount(w, other, None).unwrap(),
            // In the tick in which the car is made.
            150 => {
                place_pawn(w, late, at(48.4, 0.0, 0.0), 0.0);
                start_mount_on(w, late, new.unwrap(), 0).unwrap();
            }
            _ => {}
        });
        let mirror = |w: &mut World, pawn| {
            let net = *w.get::<NetPawn>(pawn).unwrap();
            (net, w.get::<NetTeleport>(pawn).unwrap().seq)
        };
        let before = session.world(|w| [driver, other].map(|pawn| mirror(w, pawn)));
        session.tick();
        let after = session.world(|w| [driver, other].map(|pawn| mirror(w, pawn)));
        for (i, (got_in, got_out)) in [(20, 70), (30, 110)].into_iter().enumerate() {
            // A cut where they get out, and no other: a seat's place is its vehicle's.
            let cut = after[i].1 != before[i].1;
            assert_eq!(cut, t == got_out, "pawn {i}, tick {t}");
            if (got_in + 1..got_out).contains(&t) {
                assert_eq!(after[i].0, before[i].0, "pawn {i}, tick {t}");
            }
        }
        if t == 150 {
            session.world(|w| {
                assert!(w.get::<Riding>(late).is_some());
                // Not where it was before it got in.
                let is = w.get::<NetPawn>(late).unwrap().feet();
                let off = is.relative_to(at(48.4, 0.0, 0.0)).length();
                assert!(off < 0.1, "{is:?}");
            });
        }
        game.push(session.world(|w| {
            [driver, other, late].map(|pawn| {
                let riding = w.get::<Riding>(pawn)?;
                Some(riding.seat)
            })
        }));
    }
    let file = session.finish(file);
    let mut play = watch(file, nothing);
    let mut changes = 0;
    for (t, want) in game.iter().enumerate() {
        play.app.step_ticks(1);
        let is = seats(&play);
        changes += usize::from(t > 0 && game[t - 1] != *want);
        // The car made in this tick has a name from the next on.
        let want = if t == 150 { [None; 3] } else { *want };
        assert_eq!(is, want, "tick {t}");
    }
    assert_eq!(changes, 6);
}

#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Copy,
    Debug,
    PartialEq,
)]
#[replicated(stream = event, condition = All)]
struct CarNumber {
    number: u8,
}

impl Component for CarNumber {}

fn with_numbers(b: &mut ReplicationRegistryBuilder) {
    b.register::<CarNumber>().unwrap();
}

#[test]
fn a_games_own_component_is_recorded() {
    let mut session = Session::with(Kind::Recordable, false, with_numbers);
    let cars = [0.0, 6.0].map(|x| session.car(at(30.0 + x, RIDE_M, 0.0), 0.0));
    session.world(|w| {
        for (car, number) in cars.into_iter().zip([7, 46]) {
            w.insert(car, CarNumber { number }).unwrap();
        }
    });
    let file = session.record(60);
    session.ticks(10);
    session
        .world(|w| w.insert(cars[1], CarNumber { number: 99 }).map(drop))
        .unwrap();
    session.ticks(10);
    let mut play = watch(session.finish(file), with_numbers);
    let numbers = |play: &Playback| {
        let mut w = play.world.lock().unwrap();
        let mut all: Vec<u8> = w.query::<&CarNumber>().iter(&w).map(|c| c.number).collect();
        all.sort_unstable();
        all
    };
    play.app.step_ticks(5);
    assert_eq!(numbers(&play), [7, 46]);
    play.app.step_ticks(10);
    assert_eq!(numbers(&play), [7, 99]);
}

#[test]
fn a_second_recording_starts_clean() {
    let mut session = Session::new(Kind::Recordable);
    let stays = session.car(at(30.0, RIDE_M, 0.0), 0.0);
    let goes = session.car(at(40.0, RIDE_M, 0.0), 0.0);
    let (_, out) = session.player(at(-10.0, 0.0, 0.0), 0.0);
    let (_, driver) = session.player(at(28.4, 0.0, 0.0), 0.0);
    session
        .world(|w| start_mount_on(w, driver, stays, 0).map(drop))
        .unwrap();
    let (_, moved) = session.player(at(-30.0, 0.0, 0.0), 0.0);
    let file = session.record(60);
    session.ticks(90);
    let one = session.finish(file);
    // A minute on, with nothing recorded.
    session.ticks(60 * HZ / 2);
    session.world(|w| {
        w.despawn(goes).unwrap();
        stop_recording(w, out);
        place_pawn(w, moved, at(-60.0, 0.0, 0.0), 0.0);
    });
    let new = session.car(at(60.0, RIDE_M, 5.0), 0.0);
    session.ticks(60 * HZ / 2);
    let file = session.record(60);
    let cut = seq(&session, moved);
    session.ticks(90);
    assert_eq!(seq(&session, moved), cut, "starting is no jump");
    let want = [stays, new].map(|e| session.place(e).position);
    let two = session.finish(file);

    let play = |file: Vec<u8>, at_tick: u32| {
        let mut play = watch(file, nothing);
        play.app.step_ticks(at_tick);
        assert_eq!(play.player.lock().unwrap().last_error(), None);
        let pawns = seats(&play);
        let mut w = play.world.lock().unwrap();
        let mut at: Vec<WorldPos> = vehicles(&mut w)
            .iter()
            .map(|e| w.get::<NetVehicle>(*e).unwrap().position())
            .collect();
        at.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        (at, pawns)
    };
    let (at, pawns) = play(one, 89);
    assert_eq!(at.len(), 2);
    assert_eq!(pawns, [None, Some(0), None]);
    let (at, pawns) = play(two, 90);
    assert_eq!(at.len(), 2);
    for (is, want) in at.iter().zip(want) {
        assert!(is.relative_to(want).length() < 0.01, "{is:?} {want:?}");
    }
    assert_eq!(pawns, [Some(0), None]);
}

/// It has its name before the tick, and is gone before the tick is written.
#[test]
fn what_goes_in_the_first_tick_is_not_in_the_file() {
    let mut session = Session::new(Kind::Recordable);
    let stays = session.car(at(30.0, RIDE_M, 0.0), 0.0);
    let goes = session.car(at(40.0, RIDE_M, 0.0), 0.0);
    session.world(|w| {
        let desc = euc_ecs::SystemDesc {
            name: "test.despawn",
            reads: &[],
            writes: &[],
        };
        w.add_system_after(SESSION_RECORD, desc, move |w| {
            if w.is_alive(goes) {
                w.despawn(goes).unwrap();
            }
        });
    });
    let file = session.record(60);
    session.ticks(90);
    let want = session.place(stays).position;
    let mut play = watch(session.finish(file), nothing);
    for tick in 0..90 {
        play.app.step_ticks(1);
        let all = vehicles(&mut play.world.lock().unwrap());
        assert_eq!(all.len(), 1, "tick {tick}");
    }
    let mut w = play.world.lock().unwrap();
    let car = vehicles(&mut w)[0];
    let is = w.get::<NetVehicle>(car).unwrap().position();
    assert!(is.relative_to(want).length() < 0.01);
}

#[test]
fn a_save_does_not_see_the_recording() {
    let save = |recorded: bool| {
        let mut play = Play::new(if recorded {
            Kind::Recordable
        } else {
            Kind::Bare
        });
        let file = recorded.then(|| play.session.record(60));
        play.session.world(|w| {
            let mut all: Vec<Entity> = play.players.iter().map(|p| p.1).collect();
            all.push(play.car);
            for e in all {
                persist(w, e).unwrap();
            }
        });
        for t in 0..200 {
            play.tick(t);
        }
        let header = SaveHeader {
            game_version: "1".into(),
            timestamp_unix_secs: 0,
            playtime_secs: 0.0,
            kind: SaveKind::Manual,
        };
        let game = play
            .session
            .world(|w| capture_save(w, &[], header).unwrap());
        if let Some(file) = file {
            play.session.finish(file);
        }
        SaveCodec::default().encode(&game).unwrap()
    };
    let (without, with) = (save(false), save(true));
    assert!(without.len() > 500, "{}", without.len());
    assert!(
        without == with,
        "{} and {} bytes",
        without.len(),
        with.len()
    );
}

#[test]
fn a_networked_world_is_refused() {
    for side in [NetSide::Server, NetSide::Client] {
        let (mut world, _) = game_world(None);
        plugin(side).install(&mut world);
        let refused = SessionRecordPlugin.install(&mut world).unwrap_err();
        assert_eq!(refused, SessionRecordError::Networked);
        assert!(refused.to_string().contains("start_replay"), "{refused}");
    }
    let (mut world, _) = game_world(None);
    SessionRecordPlugin.install(&mut world).unwrap();
    assert_eq!(
        SessionRecordPlugin.install(&mut world),
        Err(SessionRecordError::AlreadyInstalled)
    );
}

/// The mirrors stand still in a tick that no file has.
#[test]
fn nothing_is_written_while_nothing_is_recorded() {
    let mut session = Session::new(Kind::Recordable);
    let car = session.car(at(30.0, RIDE_M, 0.0), 10.0);
    let (walker, pawn) = session.player(at(-10.0, 0.0, 0.0), 0.0);
    let mirrors = |session: &Session| {
        session.world(|w| {
            (
                *w.get::<NetVehicle>(car).unwrap(),
                *w.get::<NetPawn>(pawn).unwrap(),
                w.get::<NetId>(car).is_some(),
            )
        })
    };
    let made = mirrors(&session);
    let run = |session: &mut Session| {
        for _ in 0..30 {
            session.world(|w| walk(w, walker, 0.0, 1.0));
            session.tick();
        }
    };
    run(&mut session);
    assert_eq!(mirrors(&session), made);
    assert_eq!(session.world(|w| w.resource::<Recording>().copied()), None);
    let file = session.record(60);
    run(&mut session);
    let last = mirrors(&session);
    assert!(last != made && last.2);
    session.finish(file);
    run(&mut session);
    assert_eq!(mirrors(&session), last);
}

/// Physics alone; with gameplay; with vehicles; and in another order.
#[test]
fn every_kind_of_world_builds_its_schedule() {
    // Gameplay, vehicles, animation, a race; and which of them come after the recorder.
    for (gameplay, vehicles, animation, race, first) in [
        (false, false, false, false, false),
        (true, false, true, false, false),
        (false, true, false, false, false),
        (false, true, true, false, false),
        (false, true, true, false, true),
        (true, true, true, false, false),
        (true, true, true, false, true),
        (true, true, true, true, false),
        (true, true, true, true, true),
    ] {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        world.set_executor(euc_ecs::ExecutorMode::Deterministic);
        let physics = PhysicsPlugin::new(PhysicsWorldDesc::default());
        physics.install(&mut world).unwrap();
        if first {
            SessionRecordPlugin.install(&mut world).unwrap();
        }
        if gameplay {
            GameplayPlugin::default().install(&mut world).unwrap();
            CombatPlugin.install(&mut world);
        }
        if animation {
            euc_animation::AnimationPlugin::default().install(&mut world);
        }
        if vehicles {
            VehiclesPlugin.install(&mut world).unwrap();
        }
        if race {
            euc_narrative::race::add_race_systems(&mut world);
        }
        if !first {
            SessionRecordPlugin.install(&mut world).unwrap();
        }
        world.insert_resource(Recording(Some(1)));
        world.run_schedule();
        let report = world.schedule_report(euc_ecs::ScheduleLabel::Tick);
        let what = format!("{gameplay} {vehicles} {animation} {race} {first}: {report:?}");
        assert!(report.cycles.is_empty(), "{what}");
        assert!(!what.contains(SESSION_RECORD), "{what}");
        if race {
            let order = world.planned_order(euc_ecs::ScheduleLabel::Tick);
            let place = |name: &str| order.iter().position(|n| *n == name).unwrap();
            assert!(place(euc_narrative::race::RACE_FOLLOW) < place(SESSION_RECORD));
        }
    }
}

/// A pawn's mirrors say what the game has, whichever of it changes; and a vehicle's from the first
/// recorded tick on.
#[test]
fn what_is_written_is_what_the_game_has() {
    let mut session = Session::new(Kind::Recordable);
    let cars = [0.0, 6.0, 12.0, 18.0].map(|x| session.car(at(30.0 + x, RIDE_M, 200.0), 0.0));
    let (walker, pawn) = session.player(at(-10.0, 0.0, 0.0), 0.0);
    let rolling = |session: &Session, throttle: f32| {
        session.world(|w| {
            for car in cars {
                drive_car(w, car, throttle, 0.0, 0.0);
            }
            walk(w, walker, 0.7, 1.0);
        });
    };
    rolling(&session, 1.0);
    session.ticks(120);
    let shown = |session: &Session| {
        session.world(|w| cars.map(|car| *w.get::<NetVehicleShown>(car).unwrap()))
    };
    let before = shown(&session);
    let file = session.record(60);
    session.tick();
    for (is, was) in shown(&session).iter().zip(&before) {
        assert_ne!(is, was, "none waits for its turn");
    }
    session.world(|w| {
        let mut params = w.get::<MovementParams>(pawn).unwrap().clone();
        params.walk_speed *= 1.5;
        w.insert(pawn, params).unwrap();
        let rig = AimRig {
            pivot_height: 1.25,
            ..AimRig::default()
        };
        w.insert(pawn, rig).unwrap();
        w.insert(pawn, AimStance::default()).unwrap();
    });
    rolling(&session, 0.0);
    session.ticks(20);
    session.world(|w| {
        w.insert(
            pawn,
            AimStance {
                side: 0.5,
                ..AimStance::default()
            },
        )
        .unwrap();
    });
    session.world(|w| w.insert_resource(Recording(Some(1_000))));
    session.world(World::run_schedule);
    session.world(|w| {
        let m = w.get::<CharacterMovement>(pawn).unwrap().clone();
        let feet = w.get::<WorldTransform>(pawn).unwrap().position;
        assert_eq!(*w.get::<NetPawn>(pawn).unwrap(), NetPawn::capture(&m, feet));
        let params = w.get::<MovementParams>(pawn).unwrap();
        assert_eq!(w.get::<NetMovementParams>(pawn).unwrap().load(), *params);
        let rig = w.get::<NetPawnRig>(pawn).unwrap().rig();
        assert_eq!(rig, *w.get::<AimRig>(pawn).unwrap());
        let stance = w.get::<AimStance>(pawn).unwrap();
        assert_eq!(
            *w.get::<NetAimStance>(pawn).unwrap(),
            NetAimStance::capture(stance)
        );
        assert!(w.get::<ExternalStep>(pawn).is_none());
        assert!(w.get::<NetworkedSeats>(cars[0]).is_none());
    });
    drop(file);
}

/// The first and the last tick of a file.
fn span(file: Vec<u8>) -> (u64, Option<u64>) {
    let play = watch(file, nothing);
    let mut player = play.player.lock().unwrap();
    let reader = player.reader_mut().unwrap();
    (reader.header().start_tick, reader.last_tick())
}

#[test]
fn a_file_begins_with_a_whole_tick_and_ends_with_the_app() {
    let mut session = Session::new(Kind::Recordable);
    session.car(at(30.0, RIDE_M, 0.0), 20.0);
    session.ticks(9);
    // Started in a tick, by the game: what is recorded had its turn before.
    let file = ReplayBytes::default();
    let out = file.clone();
    let recorder = session.recorder.clone().unwrap();
    session.app.frame_loop_mut().add_phase_callback(
        FramePhase::Tick,
        10,
        "test.start",
        move |ctx| {
            if ctx.tick.0 == 10 {
                let desc = euc_replication::ReplayDesc::new(1);
                let mut recorder = recorder.lock().unwrap();
                recorder.start(desc, Box::new(out.clone())).unwrap();
            }
        },
    );
    session.ticks(10);
    let recorder = session.recorder.clone().unwrap();
    assert!(recorder.lock().unwrap().is_recording());
    session.app.shutdown();
    assert!(!recorder.lock().unwrap().is_recording());
    assert_eq!(span(file.take()), (11, Some(19)));
}

#[test]
fn the_file_has_the_apps_tick_rate() {
    use euc_replication::*;
    let mut world = World::new(euc_ecs::WorldDesc::default());
    let registry = session_registry(&mut world, nothing);
    let config = ReplicationConfig::default();
    let recorder = ReplicationRecorder::new(registry.clone(), &config).unwrap();
    let world = std::sync::Arc::new(std::sync::Mutex::new(world));
    let plugin = RecorderPlugin::new(world, recorder);
    let mut app = euc_kernel::App::new(euc_kernel::AppDesc {
        mode: euc_kernel::AppMode::Test,
        tick_rate: 30,
        ..euc_kernel::AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&plugin).unwrap();
    let file = ReplayBytes::default();
    let recorder = plugin.recorder();
    let start = recorder
        .lock()
        .unwrap()
        .start(ReplayDesc::new(1), Box::new(file.clone()));
    start.unwrap();
    app.step_ticks(3);
    let manifest = recorder.lock().unwrap().finish().unwrap().unwrap();
    assert_eq!(manifest.ticks, 3);
    let source = ReplaySource::Bytes(file.take().into());
    let reader = ReplayReader::open(source, &registry).unwrap();
    assert_eq!(reader.header().tick_rate, 30);
}
