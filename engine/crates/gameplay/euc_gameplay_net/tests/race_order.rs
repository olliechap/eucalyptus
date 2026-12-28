//! GAME-84: races, weapons and vehicles in one world, networked or not: it has one order for its
//! systems, whichever plugin comes first.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/session.rs"]
mod session;

use std::sync::Arc;

use cars::*;
use common::*;
use euc_ecs::{ExecutorMode, ScheduleLabel, SystemDesc, World, WorldDesc};
use euc_gameplay::order::*;
use euc_gameplay::{
    start_mount_on, CombatPlugin, GameplayPlugin, EFFECTS, LOUDNESS, RESPAWN, RIDERS, VEHICLE_SEATS,
};
use euc_gameplay_net::*;
use euc_gameplay_weapons::WeaponsPlugin;
use euc_narrative::challenge::*;
use euc_narrative::race::{add_race_systems, reset_racer, start_race, RaceRules};
use euc_netcode::SERVER_BEFORE;
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, PHYSICS_ACCESS, SYNC_OUT, TRANSFORM_ACCESS};
use euc_reflect::LocKey;
use euc_vehicles::{VehiclesPlugin, CHASSIS, DAMAGE, FOLLOW, LOD, TELEMETRY};
use session::*;

/// What a world has beside physics, gameplay, vehicles, combat and animation.
#[derive(Clone, Copy, PartialEq, Debug)]
enum With {
    Weapons,
    Side(NetSide),
    /// [`NetVehiclePlugin`], after its side.
    Vehicles(NetSide),
    Recorder,
}

/// `race`: whether it has races, and whether they come before gameplay.
fn world(with: &[With], race: Option<bool>) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    let physics = PhysicsPlugin::new(PhysicsWorldDesc::default());
    physics.install(&mut world).unwrap();
    if race == Some(true) {
        add_race_systems(&mut world);
    }
    GameplayPlugin::default().install(&mut world).unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    CombatPlugin.install(&mut world);
    euc_animation::AnimationPlugin::default().install(&mut world);
    for with in with {
        match with {
            With::Weapons => WeaponsPlugin.install(&mut world),
            With::Side(side) => {
                plugin(*side).install(&mut world);
                if *side == NetSide::Server {
                    // In place of netcode's own, which needs a transport.
                    let desc = SystemDesc {
                        name: SERVER_BEFORE,
                        reads: &[],
                        writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
                    };
                    world.add_system_before(euc_physics::POSE_COLLIDERS, desc, |_| {});
                }
            }
            With::Vehicles(side) => {
                NetVehiclePlugin::new(*side, vehicle_intent(false)).install(&mut world);
            }
            With::Recorder => SessionRecordPlugin.install(&mut world).unwrap(),
        }
    }
    if race == Some(false) {
        add_race_systems(&mut world);
    }
    world
}

#[test]
fn a_race_has_its_place_in_every_kind_of_world() {
    let sides = [NetSide::Server, NetSide::Client];
    let mut kinds = vec![
        vec![],
        vec![With::Weapons],
        vec![With::Weapons, With::Recorder],
    ];
    for side in sides {
        let (own, all) = (With::Side(side), With::Vehicles(side));
        kinds.extend([
            vec![own],
            vec![own, With::Weapons],
            vec![own, all],
            vec![own, all, With::Weapons],
        ]);
    }
    for with in &kinds {
        for race in [None, Some(false), Some(true)] {
            let what = format!("{with:?}, race {race:?}");
            println!("{what}");
            let mut world = world(with, race);
            // It refuses systems that write the same with no order between them.
            world.run_schedule();
            let report = world.schedule_report(ScheduleLabel::Tick);
            assert!(report.cycles.is_empty(), "{what}: {report:?}");

            let order = world.planned_order(ScheduleLabel::Tick);
            let has = |with_it: &With| with.contains(with_it);
            let server = has(&With::Side(NetSide::Server));
            let cars = |side| has(&With::Vehicles(side));
            // What comes after what, and whether this world has it.
            let before_the_step = [
                (RACE_HOLD, race.is_some()),
                (RIDERS, true),
                (VEHICLE_SEATS, true),
                (HAND_OVER_VEHICLES, cars(NetSide::Server)),
                (FOLLOW_VEHICLES, cars(NetSide::Client)),
                (RACE_HOLD_VEHICLES, race.is_some()),
                (LOD, true),
                (CHASSIS, true),
                (FOLLOW, true),
                (SERVER_BEFORE, server),
                (SYNC_OUT, true),
            ];
            let after_it = [
                (SYNC_OUT, true),
                (TELEMETRY, true),
                (DAMAGE, true),
                (PUBLISH_INTEREST, server),
                (WEAPONS, has(&With::Weapons)),
                (EFFECTS, true),
                (RACE_BEFORE_RESPAWN, race.is_some()),
                (RECORD_BEFORE_RESPAWN, server),
                (RESPAWN, true),
                (RESPAWN_MIRRORS, server),
                (SYNC_RIDES_LATE, cars(NetSide::Server)),
                (RECORD_MOTION, server),
                (RACE_FOLLOW, race.is_some()),
                (SESSION_RECORD, has(&With::Recorder)),
                (WEAPON_LOUDNESS, has(&With::Weapons)),
                (LOUDNESS, true),
            ];
            for names in [&before_the_step[..], &after_it] {
                let mut last = None;
                for (name, there) in names {
                    let place = order.iter().position(|n| n == name);
                    assert_eq!(place.is_some(), *there, "{what}: {name}");
                    if place.is_some() {
                        assert!(place > last, "{what}: {name} in {order:?}");
                        last = place;
                    }
                }
            }
            if server {
                // Nothing but the respawns moves a pawn between the two records.
                let of = |name: &str| order.iter().position(|n| *n == name).unwrap();
                assert_eq!(of(RECORD_BEFORE_RESPAWN) + 1, of(RESPAWN), "{what}");
            }
        }
    }
}

const GRID_Z: f64 = 100.0;

/// Three gates ahead of one grid slot.
fn course() -> ChallengeRun {
    let gate = |i: usize| GateSource {
        position: [30.0, FLOOR_Y + 2.0, GRID_Z - 20.0 * (i + 1) as f64],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 20.0,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    };
    let source = ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.race".into(),
        title: LocKey(9),
        order: GateOrder::Sequential,
        laps: 1,
        gates: (0..6).map(gate).collect(),
        grid: vec![GridSlot {
            position: [30.0, FLOOR_Y, GRID_Z],
            yaw_deg: 0.0,
        }],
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
    ChallengeRun::new(Arc::new(source.cook().unwrap()), 1, 0, HZ).unwrap()
}

/// A server's world may hold a race of what is not networked.
#[test]
fn a_servers_world_can_hold_a_race_of_its_own() {
    let mut session = Session::new(Kind::Server);
    session.world(add_race_systems);
    let car = session.unnamed_car(at(30.0, RIDE_M, 150.0), 0.0);
    let (_, driver) = session.unnamed_player(at(28.4, 0.0, 150.0), 0.0);
    session.tick();
    session
        .world(|w| start_mount_on(w, driver, car, 0))
        .unwrap();
    session.ticks(15);
    session.world(|w| start_race(w, course(), &[driver], &RaceRules::default()).unwrap());
    let z = |session: &Session| session.place(car).position.0.z;
    let phase =
        |session: &Session| session.world(|w| w.resource::<ActiveChallenge>().unwrap().run.phase());
    assert!((z(&session) - GRID_Z).abs() < 0.1, "on the grid");
    let mut held = 0;
    while phase(&session) == RunPhase::Countdown {
        session.world(|w| drive_car(w, car, 1.0, 0.0, 0.0));
        session.tick();
        held += 1;
        assert!((z(&session) - GRID_Z).abs() < 0.1, "still, tick {held}");
    }
    assert!(held > 30, "{held}");
    for _ in 0..240 {
        session.world(|w| drive_car(w, car, 1.0, 0.0, 0.0));
        session.tick();
    }
    let gone = z(&session);
    assert!(gone < GRID_Z - 25.0, "it drives: {gone}");
    session.world(|w| reset_racer(w, 0)).unwrap();
    session.tick();
    let back = z(&session);
    assert!(
        back > gone + 0.5 && back < GRID_Z - 19.0,
        "{gone} to {back}"
    );
    let status = session.world(|w| w.resource::<ActiveChallenge>().unwrap().run.status(0));
    assert_eq!(status, Some(RacerStatus::Racing));
}
