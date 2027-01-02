//! NETC-17: hit registration on an NPC that nothing predicts. The server walks the NPC from side
//! to side across a shooter's line; clients get it through netcode's interpolation sink and draw
//! it at render time through its `VisualOffset`, like a remote pawn. Its collider is hit-relevant,
//! so the server's rewind buffer records it (no server change) and the client's drawn trace takes
//! it where it is drawn. The shooter fires a hitscan rifle with no spread at its drawn chest.

mod common;

use common::*;
use euc_ecs::{Entity, SystemDesc, With, World};
use euc_gameplay::{
    eye_of, hit_zone_collider, look_angles_to, CombatPlugin, HitZone, TagRegistry, TagTable,
};
use euc_gameplay_net::make_networked_weapon;
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_math::Vec3;
use euc_netcode::{
    HitResolved, HitVerdict, InterpolatedPose, InterpolationBuffer, LagCompensator, Predicted,
};
use euc_physics::{drawn_transform, Collider, PhysicsWorld, RigidBody, ShapeRef, WorldTransform};
use euc_replication::{NetReplicate, ReplicationRegistry};

const RIFLE: &str = r#"(
    name: "npc_rifle",
    fire_mode: Auto,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

/// The shooter fires from this script tick to `FIRE_END`.
const FIRE_START: u64 = 30;
const FIRE_END: u64 = 570;
/// The shooter's feet, and the NPC's lane `RANGE` m on along +Z.
const SHOOTER: (f64, f64) = (-18.0, 1.0);
const RANGE: f64 = 8.0;
/// The NPC: a box `NPC_HALF` about its centre, `NPC_Y` above the floor.
const NPC_HALF: Vec3 = Vec3::new(0.15, 0.9, 0.15);
const NPC_Y: f32 = 0.9;
/// It walks across the lane at `NPC_SPEED` m/s, turning every `NPC_LEG` ticks: drawn 80 ms
/// or more back, it is drawn more than its own width from where it is simulated.
const NPC_SPEED: f32 = 4.0;
const NPC_LEG: u64 = 60;

/// The server's NPC tick count.
#[derive(Default)]
struct NpcClock(u64);

impl euc_ecs::Resource for NpcClock {}

fn npc_state(tick: u64) -> TestNpc {
    let leg_s = NPC_LEG as f32 / 60.0;
    let p = tick % (2 * NPC_LEG);
    let (along, vx) = if p < NPC_LEG {
        (p as f32 / 60.0, NPC_SPEED)
    } else {
        ((2 * NPC_LEG - p) as f32 / 60.0, -NPC_SPEED)
    };
    TestNpc {
        x: SHOOTER.0 as f32 + NPC_SPEED * (along - leg_s / 2.0),
        y: NPC_Y,
        z: (SHOOTER.1 + RANGE) as f32,
        vx,
        vz: 0.0,
    }
}

fn arsenal(world: &mut World) {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(WeaponDef::from_ron(RIFLE).unwrap(), &tags)
        .unwrap();
}

/// `test.npc`, before physics' sync in on the server: the NPC walks, and its body follows its
/// `WorldTransform`.
fn walk_npc(world: &mut World) {
    let tick = {
        let clock = world.resource_mut::<NpcClock>().unwrap();
        clock.0 += 1;
        clock.0
    };
    let npcs: Vec<Entity> = world
        .query_filtered::<Entity, With<TestNpc>>()
        .iter(world)
        .collect();
    for e in npcs {
        let s = npc_state(tick);
        world.insert(e, s).unwrap();
        world
            .insert(e, WorldTransform::at(s.interpolated_pose().0))
            .unwrap();
    }
}

/// The shooter's rifle, and the NPC: a kinematic body with a hit-relevant box.
fn server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arsenal(world);
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = world.spawn();
    world
        .insert(
            weapon,
            Weapon::new(euc_gameplay_weapons::WeaponId(0), pawns[0], &library).with_seed(0xA11),
        )
        .unwrap();
    world.insert(pawns[0], ActiveWeapon(weapon)).unwrap();
    make_networked_weapon(world, weapon, pawns[0], 0, reg.class("weapon").unwrap()).unwrap();
    let npc = world.spawn();
    let s = npc_state(0);
    world.insert(npc, s).unwrap();
    world
        .insert(npc, WorldTransform::at(s.interpolated_pose().0))
        .unwrap();
    world.insert(npc, RigidBody::kinematic()).unwrap();
    world
        .insert(npc, hit_zone_collider(ShapeRef::cuboid(NPC_HALF)))
        .unwrap();
    world
        .insert(
            npc,
            NetReplicate {
                class: reg.class("pawn").unwrap(),
                template: None,
            },
        )
        .unwrap();
    world.insert_resource(NpcClock::default());
    world.add_system_before(
        euc_physics::SYNC_IN,
        SystemDesc {
            name: "test.npc",
            reads: &[],
            writes: &[euc_physics::TRANSFORM_ACCESS],
        },
        walk_npc,
    );
    // The NPCs walk after the pawns' moves and before netcode's step (ECS-12e).
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            euc_gameplay_net::PUBLISH_RIGS,
            "test.npc",
            euc_netcode::SERVER_BEFORE,
        ],
    );
}

/// On a client, each NPC proxy gets a kinematic body with a box, hit-relevant as on the server
/// (or not, for the mutation: then the client traces it where it is simulated).
fn npc_bodies(world: &mut World, hit_relevant: bool) {
    let bare: Vec<Entity> = world
        .query_filtered::<Entity, (With<TestNpc>, With<WorldTransform>)>()
        .iter(world)
        .filter(|&e| world.get::<RigidBody>(e).is_none())
        .collect();
    for e in bare {
        world.insert(e, RigidBody::kinematic()).unwrap();
        world
            .insert(
                e,
                Collider {
                    hit_relevant,
                    ..Collider::new(ShapeRef::cuboid(NPC_HALF))
                },
            )
            .unwrap();
    }
}

fn client_with(world: &mut World, hit_relevant: bool) {
    arsenal(world);
    let system: fn(&mut World) = if hit_relevant {
        |w| npc_bodies(w, true)
    } else {
        |w| npc_bodies(w, false)
    };
    world.add_system_before(
        euc_physics::SYNC_IN,
        SystemDesc {
            name: "test.npc_bodies",
            reads: &[],
            writes: &[euc_physics::TRANSFORM_ACCESS],
        },
        system,
    );
    // Bodies join after the hit zones are posed, before the step reads them (ECS-12e).
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[euc_gameplay::HIT_ZONES, "test.npc_bodies"],
    );
}

fn place(i: usize) -> (euc_math::WorldPos, f32) {
    let _ = i;
    (
        euc_gameplay::harness::wp(SHOOTER.0, 0.0, SHOOTER.1),
        std::f32::consts::PI,
    )
}

fn script_for(_: usize, t: u64) -> &'static [&'static str] {
    if (FIRE_START..FIRE_END).contains(&t) {
        &["fire"]
    } else {
        &[]
    }
}

/// The shooter's look at the NPC's chest as drawn this frame.
fn aim(world: &mut World, _: usize) -> Option<(f32, f32)> {
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<euc_gameplay_net::NetPawn>)>()
        .iter(world)
        .next()?;
    let npc = world
        .query_filtered::<Entity, With<TestNpc>>()
        .iter(world)
        .next()?;
    let at = drawn_transform(world, npc)?;
    let point = at.position.offset(Vec3::new(0.0, 0.3, 0.0));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

/// A client that draws remote entities at least 80 ms back, so the swinging NPC is drawn well
/// away from where it is simulated.
fn late_drawing() -> euc_netcode::NetcodeConfig {
    let mut config = euc_netcode::NetcodeConfig::default();
    config.interpolation.delay_min_ms = 80.0;
    config
}

fn scene(client: fn(&mut World)) -> Scene {
    Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: |_| &[],
            server,
            client,
            place: Some(place),
            script_for: Some(script_for),
            aim: Some(aim),
            server_netcode: None,
            client_netcode: Some(late_drawing),
            frames_per_tick: 1,
            press_views: false,
            press_ignored: false,
            tick_interpolation: false,
            frame_presentation: false,
            camera: None,
            channels: None,
            joins_at_once: None,
            server_workers: None,
            tick_hz: 60,
            client_tick_hz: None,
            server_plugins: None,
            client_plugins: None,
            anim: false,
            anim_server_only: false,
            anim_predict: None,
            before_anim_predict: None,
            client_on_other_step: false,
            vehicles: false,
            backs: false,
            host_script: None,
            before_predict: None,
        },
    )
}

/// Runs the script; the server's verdicts, how far the client drew the NPC from its simulated
/// pose at most, and whether the client sampled it from a buffer.
fn run(scene: &mut Scene) -> (Vec<HitResolved>, f64, bool) {
    scene.connect_and_own();
    let mut resolved = Vec::new();
    let mut apart: f64 = 0.0;
    let mut buffered = false;
    for _ in 0..SCRIPT + 60 {
        scene.frame();
        {
            let w = scene.server_world.lock().unwrap();
            resolved.extend(w.read_events::<HitResolved>());
        }
        let mut w = scene.clients[0].world.lock().unwrap();
        let npc = w.query_filtered::<Entity, With<TestNpc>>().iter(&w).next();
        if let Some(npc) = npc {
            buffered |= w.get::<InterpolationBuffer<TestNpc>>(npc).is_some();
            if let (Some(sim), Some(drawn)) = (
                w.get::<WorldTransform>(npc).copied(),
                drawn_transform(&w, npc),
            ) {
                apart = apart.max(sim.position.distance(drawn.position));
            }
        }
    }
    (resolved, apart, buffered)
}

fn confirmed_in_body(resolved: &[HitResolved]) -> usize {
    let body = HitZone::Body as u8;
    resolved
        .iter()
        .filter(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == body))
        .count()
}

/// The server rewinds the NPC (its hit-relevant box is in the rewind buffer, within
/// `physics.rewind_max_colliders`), and the client traces it where it draws it: shots aimed at its
/// drawn chest are confirmed in the body zone.
#[test]
fn a_shot_at_a_moving_npcs_drawn_pose_is_confirmed() {
    let mut s = scene(|w| client_with(w, true));
    let (resolved, apart, buffered) = run(&mut s);
    assert!(buffered, "the NPC came through the interpolation sink");
    assert!(
        apart > 0.25,
        "drawn at most {apart} m from where it is simulated"
    );
    let confirmed = confirmed_in_body(&resolved);
    eprintln!(
        "{confirmed} of {} confirmed: {:?}",
        resolved.len(),
        resolved.iter().map(|r| r.verdict).collect::<Vec<_>>()
    );
    assert!(resolved.len() >= 40, "{} claims", resolved.len());
    assert!(
        confirmed * 100 >= resolved.len() * 95,
        "{confirmed} of {} confirmed",
        resolved.len()
    );
    assert!(resolved
        .iter()
        .all(|r| r.rewind_ms > 0.0 || r.claim.target.is_none()));
    let w = s.server_world.lock().unwrap();
    let stats = w
        .resource::<PhysicsWorld>()
        .unwrap()
        .rewind()
        .unwrap()
        .stats();
    assert_eq!(stats.dropped, 0, "{stats:?}");
    let lc = w.resource::<LagCompensator>().unwrap();
    let v = lc.connection_stats(s.conn(0).unwrap()).unwrap().verdicts;
    assert_eq!(v.unmatched, 0, "{v:?}");
}

/// The mutation: with the client tracing the NPC at its simulated pose (its box not
/// hit-relevant on the client, so `DrawnBodies` leaves out its `VisualOffset`), the same shots at
/// its drawn chest are adjusted or miss.
#[test]
fn ignoring_the_npcs_drawn_pose_loses_the_shots() {
    let mut s = scene(|w| client_with(w, false));
    let (resolved, apart, _) = run(&mut s);
    assert!(apart > 0.25, "{apart}");
    let confirmed = confirmed_in_body(&resolved);
    eprintln!(
        "{confirmed} of {} confirmed, drawn up to {apart} m off",
        resolved.len()
    );
    assert!(resolved.len() >= 40, "{} claims", resolved.len());
    // The shots the client traced past the NPC's simulated box are the server's alone (the
    // client claimed a miss), or adjusted: at least a third of them, where the correct trace
    // above confirms 95%.
    let lost = resolved.len() - confirmed;
    assert!(
        lost * 3 >= resolved.len(),
        "{confirmed} of {} confirmed",
        resolved.len()
    );
    assert!(resolved.iter().all(|r| matches!(
        r.verdict,
        HitVerdict::Confirmed { .. } | HitVerdict::ServerOnly { .. } | HitVerdict::Adjusted { .. }
    )));
}
