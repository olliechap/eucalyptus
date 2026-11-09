//! GAME-14: the server fills netcode's validation limits from the same weapon library and
//! movement params the game uses, follows a change in the tick it happens, keeps a pawn's own
//! envelope with a decrease held for its stop time, and never puts either on a client.

mod common;
use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{CombatPlugin, MovementMode, MovementParams, TagRegistry, TagTable};
use euc_gameplay_net::{fire_limits, mode_code, validation_coverage};
use euc_gameplay_weapons::{WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_netcode::{NetValidation, ValidationLimits};
use euc_replication::ReplicationRegistry;

const RIFLE: &str = r#"(
    name: "test_rifle",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 10.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 8,
    reload_secs: 0.5,
    spread: (base_deg: 0.3, per_shot_deg: 0.25, max_deg: 3.0, recovery_deg_per_s: 6.0, aim_multiplier: 0.4),
)"#;

const BURST: &str = r#"(
    name: "test_burst",
    fire_mode: Burst(count: 3),
    rpm: 900.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 12.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 9,
    reload_secs: 0.5,
)"#;

fn tags() -> TagRegistry {
    TagRegistry::from_table(&TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    })
    .unwrap()
}

fn arsenal(world: &mut World, _reg: &ReplicationRegistry, _pawns: &[Entity]) {
    world.insert_resource(tags());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = tags();
    world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(WeaponDef::from_ron(RIFLE).unwrap(), &tags)
        .unwrap();
}

fn scene() -> Scene {
    Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            server: arsenal,
            ..Setup::pawn()
        },
    )
}

/// Every weapon in the server's library has the limits derived from its def at 60 Hz.
fn assert_matches_library(w: &World) {
    let limits = w.resource::<ValidationLimits>().unwrap();
    let library = w.resource::<WeaponLibrary>().unwrap();
    assert_eq!(limits.tick_hz(), HZ);
    assert_eq!(limits.weapons().count(), library.len());
    for (id, def) in library.iter() {
        assert_eq!(
            limits.fire(id.0),
            Some(&fire_limits(def, HZ)),
            "{}",
            def.name
        );
    }
}

#[test]
fn limits_come_from_the_servers_assets_and_follow_a_change() {
    let mut scene = scene();
    scene.connect_and_own();
    scene.frames(5);
    let generation = {
        let mut w = scene.server_world.lock().unwrap();
        assert_matches_library(&w);
        let limits = w.resource::<ValidationLimits>().unwrap();
        assert_eq!(
            limits.fire(0).unwrap().min_interval_ticks,
            6,
            "600 rpm at 60 Hz"
        );
        assert_eq!(limits.fire(0).unwrap().burst, None);
        let generation = limits.generation();
        assert!(validation_coverage(&mut w).is_ok());
        // A weapon added mid-match.
        w.resource_mut::<WeaponLibrary>()
            .unwrap()
            .add(WeaponDef::from_ron(BURST).unwrap(), &tags())
            .unwrap();
        generation
    };
    scene.frames(1);
    let generation = {
        let mut w = scene.server_world.lock().unwrap();
        assert_matches_library(&w);
        let limits = w.resource::<ValidationLimits>().unwrap();
        assert_eq!(limits.fire(1).unwrap().burst, Some(3));
        assert!(limits.generation() > generation);
        let generation = limits.generation();
        // The asset edited: the rifle reloaded at 300 rpm.
        let mut edited = WeaponLibrary::new();
        let mut def = WeaponDef::from_ron(RIFLE).unwrap();
        def.rpm = 300.0;
        edited.add(def, &tags()).unwrap();
        edited
            .add(WeaponDef::from_ron(BURST).unwrap(), &tags())
            .unwrap();
        w.insert_resource(edited);
        generation
    };
    scene.frames(1);
    let w = scene.server_world.lock().unwrap();
    assert_matches_library(&w);
    let limits = w.resource::<ValidationLimits>().unwrap();
    assert_eq!(limits.fire(0).unwrap().min_interval_ticks, 12);
    assert!(limits.generation() > generation);
}

#[test]
fn a_client_world_holds_no_validation_data() {
    let mut scene = scene();
    scene.connect_and_own();
    scene.frames(30);
    let server_pawn = scene.pawns[0];
    assert!(scene
        .server_world
        .lock()
        .unwrap()
        .get::<NetValidation>(server_pawn)
        .is_some());
    let mut w = scene.clients[0].world.lock().unwrap();
    assert!(w.resource::<ValidationLimits>().is_none());
    assert_eq!(w.query::<&NetValidation>().iter(&w).count(), 0);
}

#[test]
fn a_pawns_envelope_follows_its_params_and_holds_a_decrease() {
    let mut scene = scene();
    scene.connect_and_own();
    scene.frames(5);
    let pawn = scene.pawns[0];
    let sprint = mode_code(MovementMode::Sprinting);
    let speed = |scene: &Scene| {
        scene
            .server_world
            .lock()
            .unwrap()
            .get::<NetValidation>(pawn)
            .and_then(|v| v.envelope(sprint).copied())
            .map(|e| e.max_horizontal_mps)
    };
    let base = MovementParams::default();
    assert_eq!(speed(&scene), Some(base.sprint_speed));
    // A buff: the envelope rises in the tick it lands.
    let mut buffed = base.clone();
    buffed.sprint_speed *= 1.5;
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(pawn, buffed.clone())
        .unwrap();
    scene.frames(1);
    assert_eq!(speed(&scene), Some(buffed.sprint_speed));
    // The buff ends: the higher envelope holds for the stop time (0.08 s, 5 ticks, and one more).
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(pawn, base.clone())
        .unwrap();
    let mut held = 0;
    while speed(&scene) == Some(buffed.sprint_speed) {
        scene.frame();
        held += 1;
        assert!(held < 30, "the decrease never took effect");
    }
    assert_eq!(speed(&scene), Some(base.sprint_speed));
    assert!((5..=7).contains(&held), "held {held} ticks");
}
