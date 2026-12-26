//! VEH-13: a boat on a swell, driven over the network. Every step reads the water as it is at its
//! own tick, on the server, in a prediction and in a re-simulation.

#[path = "common/cars.rs"]
mod cars;
mod common;

use cars::*;
use common::*;
use euc_asset_db::AssetId;
use euc_ecs::{Entity, World};
use euc_env_water::{
    GerstnerWave, OceanSettings, OceanWaves, WaterBody, WaterBodyId, WaterShape, WaterWorld,
};
use euc_math::{Vec2, Vec3};
use euc_replication::ReplicationRegistry;
use euc_vehicles::{examples, VehicleModel, VehicleModels};

const BOAT: AssetId = AssetId(0x1_0000_0000_0000_000b);
const X: f64 = 60.0;

/// 1 m from trough to crest, every 5 s, around the height of the other scenes' floor.
fn sea(world: &mut World, phase_rad: f32) {
    let length = 9.81 * 25.0 / std::f64::consts::TAU;
    let wave = GerstnerWave {
        direction: Vec2::new(0.6, 0.8),
        wavelength_m: length as f32,
        amplitude_m: 0.5,
        chop_m: 0.0,
        phase_rad,
    };
    let settings = OceanSettings {
        waves: OceanWaves::Waves(vec![wave]),
        ..OceanSettings::calm(FLOOR_Y)
    };
    let mut water = WaterWorld::new(60).unwrap();
    let body = WaterBody::new(WaterShape::Ocean);
    water.insert(WaterBodyId(1), body).unwrap();
    water.set_ocean(settings, 0, 0).unwrap();
    world.insert_resource(water);

    // The pawns' platform, above the crests.
    slab(world, at(0.0, 9.0, 0.0), Vec3::new(20.0, 1.0, 20.0));
    let boat = VehicleModel::new(examples::boat().unwrap()).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(BOAT, boat);
}

fn afloat(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    sea(world, 0.0);
    spawn_model(world, reg, BOAT, at(X, 0.3, 0.0), 0.0);
}

/// Off along the swell, round to both sides and astern: (corrections, the largest in metres).
fn trip(link: Link, client: fn(&mut World)) -> (usize, f32) {
    let setup = Setup {
        server: afloat,
        client,
        ..driving(|_, t| match t {
            0..240 => &["slot_1"],
            240..420 => &["slot_1", "aim"],
            420..600 => &["slot_1", "reload"],
            _ => &["slot_0"],
        })
    };
    let (mut scene, boat, mut log) = drive_alone(link, setup);
    leave_pawn(&scene, 0);
    run(&mut scene, &mut log, boat, 120);
    log.corrections.clear();
    let from = server_tick(&scene);
    run(&mut scene, &mut log, boat, 780);
    let largest = log.corrections.iter().fold(0.0f32, |m, c| m.max(c.1));
    let states = log.server.range(from..).map(|(_, s)| s.position());
    let heights: Vec<f64> = states.map(|p| p.0.y - FLOOR_Y).collect();
    let rises = heights.iter().copied().fold(f64::MIN, f64::max)
        - heights.iter().copied().fold(f64::MAX, f64::min);
    let went = log.server.last_key_value().unwrap().1.position();
    let went = went.relative_to(at(X, 0.0, 0.0)).length();
    println!(
        "{} corrections of {largest} m at most in 13 s, {:?} apart as first predicted, {} ticks \
         run again; {went} m away, rising {rises} m",
        log.corrections.len(),
        log.apart(from),
        totals(&scene, 0).ticks_resimulated,
    );
    assert_eq!(stats(&scene, 0).started, 1);
    assert!(went > 20.0 && rises > 0.5, "it drove over the swell");
    (log.corrections.len(), largest)
}

#[test]
fn a_boat_on_a_swell_is_predicted_at_100_ms_with_loss() {
    // 50 ms each way.
    let link = Link {
        latency_ms: 50.0,
        loss: 0.1,
    };
    let (count, largest) = trip(link, |world| sea(world, 0.0));
    assert!(count < 80 && largest < 0.1, "{count} of {largest}");
}

/// The same drive on a client whose swell runs a little late shows it: about a sixth of a second.
#[test]
fn a_swell_that_is_late_is_seen() {
    let (count, _) = trip(clean(50.0), |world| sea(world, 0.2));
    let (right, _) = trip(clean(50.0), |world| sea(world, 0.0));
    assert!(count > 4 * right + 10, "{count} and {right}");
}

/// The ticks run again after a push on the server read the water of their own ticks: that one
/// correction puts the boat right, where another tick's water would need one after another.
#[test]
fn a_correction_on_a_swell_is_one_correction() {
    let setup = Setup {
        server: afloat,
        client: |world| sea(world, 0.0),
        ..driving(|_, _| &["slot_1"])
    };
    let (mut scene, boat, mut log) = drive_alone(clean(50.0), setup);
    leave_pawn(&scene, 0);
    run(&mut scene, &mut log, boat, 200);
    log.corrections.clear();
    let before = totals(&scene, 0).ticks_resimulated;
    shove(&scene, boat, Vec3::new(0.4, 0.0, 0.0), Vec3::ZERO);
    run(&mut scene, &mut log, boat, 120);
    let again = totals(&scene, 0).ticks_resimulated - before;
    println!("{again} ticks run again: {:?}", log.corrections);
    assert!(again >= 5);
    assert!((0.35..0.45).contains(&log.corrections[0].1));
    assert!(log.corrections.len() <= 3);
    let apart = now_apart(&mut scene, &mut log, 0, boat);
    println!("{apart:?}");
    assert!(apart.0 < 0.02 && apart.1 < 0.2, "{apart:?}");
}
