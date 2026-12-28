//! GAME-84: races beside weapons and on a server: such a world has one order for its systems,
//! whichever plugin comes first.

mod common;

use common::*;
use euc_ecs::{ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_gameplay::{CombatPlugin, GameplayPlugin};
use euc_gameplay_net::*;
use euc_gameplay_weapons::{WeaponsPlugin, WEAPONS, WEAPON_LOUDNESS};
use euc_narrative::race::{add_race_systems, RACE_FOLLOW};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc};
use euc_vehicles::VehiclesPlugin;

/// What a world has beside physics, gameplay, vehicles, combat and animation.
#[derive(Clone, Copy, PartialEq, Debug)]
enum With {
    Weapons,
    Side(NetSide),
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
    let (server, client) = (With::Side(NetSide::Server), With::Side(NetSide::Client));
    for with in [
        &[][..],
        &[With::Weapons],
        &[With::Weapons, With::Recorder],
        &[server],
        &[server, With::Weapons],
        &[client],
        &[client, With::Weapons],
    ] {
        for race in [None, Some(false), Some(true)] {
            let mut world = world(with, race);
            // It refuses systems that write the same with no order between them.
            world.run_schedule();
            let what = format!("{with:?}, race {race:?}");
            let report = world.schedule_report(ScheduleLabel::Tick);
            assert!(report.cycles.is_empty(), "{what}: {report:?}");
            let order = world.planned_order(ScheduleLabel::Tick);
            // Those of them that this world has.
            for names in [
                &["race.hold", "gameplay.riders"][..],
                &[
                    "gameplay.vehicle_seats",
                    "gameplay_net.follow_vehicles",
                    "race.hold_vehicles",
                    "vehicles.lod",
                ],
                &["vehicles.damage", WEAPONS, "gameplay.effects"],
                &[
                    "race.before_respawn",
                    RECORD_BEFORE_RESPAWN,
                    "gameplay.respawn",
                    RESPAWN_MIRRORS,
                    SYNC_RIDES_LATE,
                    RECORD_MOTION,
                    RACE_FOLLOW,
                    SESSION_RECORD,
                    WEAPON_LOUDNESS,
                    "gameplay.loudness",
                ],
            ] {
                let places: Vec<usize> = names
                    .iter()
                    .filter_map(|name| order.iter().position(|n| n == name))
                    .collect();
                assert!(places.is_sorted(), "{what}: {names:?}");
                assert!(places.len() > 1 || race.is_none(), "{what}: {names:?}");
            }
            if with.contains(&With::Side(NetSide::Server)) {
                // Nothing but the respawns moves a pawn between the two records.
                let of = |name: &str| order.iter().position(|n| *n == name).unwrap();
                assert_eq!(of(RECORD_BEFORE_RESPAWN) + 1, of("gameplay.respawn"));
            }
        }
    }
}
