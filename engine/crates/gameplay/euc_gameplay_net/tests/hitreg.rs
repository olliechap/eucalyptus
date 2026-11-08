//! NETC-06: hit registration. Pairs of players face each other 8 m apart across the course's
//! open floor: in each pair a shooter stands still with an over-the-shoulder aim rig (every
//! networked pawn has one) and fires a hitscan rifle with no spread or recoil at the chest (or
//! the head) of its target as the shooter's client draws it, while the target strafes from side
//! to side and turns. Each pawn has a head: a hit-zone collider entity, a child of the pawn, on
//! both sides. Each shot's hit claim goes to the server with the frame that fired it; the server
//! traces the shot itself in the world rewound to the shooter's view and judges the claim.
//!
//! The 16-player suite is ignored for its run time:
//!
//! ```text
//! cargo test -p euc_gameplay_net --test hitreg -- --ignored --nocapture
//! ```

mod common;

use common::*;
use euc_ecs::{ChildOf, Component, Entity, SystemDesc, With, Without, World};
use euc_gameplay::{
    eye_of, hit_zone_collider, look_angles_to, CombatPlugin, GameplayClock, HitZone,
    HitZoneCollider, TagRegistry, TagTable,
};
use euc_gameplay_net::{make_networked_weapon, NetPawn};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{HitResolved, HitVerdict, LagCompensator, Predicted, VerdictCounts};
use euc_physics::{drawn_transform, RigidBody, ShapeRef, WorldTransform};
use euc_replication::ReplicationRegistry;

const RIFLE: &str = r#"(
    name: "hitreg_rifle",
    fire_mode: Auto,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

/// The gap between a shooter and its target, metres.
const RANGE: f32 = 8.0;
/// Script ticks a target strafes one way.
const LEG: u64 = 30;
/// The rifle fires from this script tick to `FIRE_END`.
const FIRE_START: u64 = 30;
const FIRE_END: u64 = 570;
/// A head: a box above the pawn's 1.8 m capsule, clear of it so the pawn's own movement never
/// meets it.
const HEAD_Y: f32 = 1.95;
const HEAD_HALF: Vec3 = Vec3::new(0.15, 0.1, 0.15);
/// Chest height, on the capsule.
const CHEST_Y: f32 = 1.2;

/// On a pawn: its head entity.
#[derive(Clone, Copy, Debug)]
struct HasHead;

impl Component for HasHead {}

/// `test.heads`, before physics' sync in, on every side: each networked pawn gets a head, and
/// each head is put on its pawn's pose, rotation and all, so both bodies reach physics together.
fn heads(world: &mut World) {
    let bare: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<HasHead>)>()
        .iter(world)
        .collect();
    for pawn in bare {
        let Some(at) = world.get::<WorldTransform>(pawn).copied() else {
            continue;
        };
        let head = world.spawn();
        world.insert(head, at).unwrap();
        world.insert(head, RigidBody::kinematic()).unwrap();
        world
            .insert(head, hit_zone_collider(ShapeRef::cuboid(HEAD_HALF)))
            .unwrap();
        world
            .insert(
                head,
                HitZoneCollider {
                    owner: pawn,
                    zone: HitZone::Head,
                },
            )
            .unwrap();
        world.insert(head, ChildOf(pawn)).unwrap();
        world.insert(pawn, HasHead).unwrap();
    }
    let all: Vec<(Entity, Entity)> = world
        .query::<(Entity, &HitZoneCollider)>()
        .iter(world)
        .map(|(e, z)| (e, z.owner))
        .collect();
    for (head, pawn) in all {
        let Some(at) = world.get::<WorldTransform>(pawn).copied() else {
            continue;
        };
        let pose = WorldTransform {
            position: at
                .position
                .offset(at.rotation.rotate(Vec3::new(0.0, HEAD_Y, 0.0))),
            rotation: at.rotation,
        };
        if world.get::<WorldTransform>(head) != Some(&pose) {
            world.insert(head, pose).unwrap();
        }
    }
}

fn add_heads(world: &mut World) {
    world.add_system_before(
        euc_physics::SYNC_IN,
        SystemDesc {
            name: "test.heads",
            reads: &[],
            writes: &[euc_physics::TRANSFORM_ACCESS],
        },
        heads,
    );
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
    add_heads(world);
}

/// A rifle for every shooter (the even pawns).
fn arm_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arsenal(world);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let id = euc_gameplay_weapons::WeaponId(0);
    for (p, &pawn) in pawns
        .iter()
        .enumerate()
        .filter(|(p, _)| p.is_multiple_of(2))
    {
        let weapon = world.spawn();
        world
            .insert(
                weapon,
                Weapon::new(id, pawn, &library).with_seed(0xA11 + p as u64),
            )
            .unwrap();
        world.insert(pawn, ActiveWeapon(weapon)).unwrap();
        make_networked_weapon(world, weapon, pawn, 0, class).unwrap();
    }
}

/// Pair `i / 2` along x on the open floor west of the course's features: the shooter at z = 1
/// facing +Z, its target `RANGE` further on facing back.
fn place(i: usize) -> (WorldPos, f32) {
    let x = -18.0 + 3.5 * (i / 2) as f64;
    if i.is_multiple_of(2) {
        (euc_gameplay::harness::wp(x, 0.0, 1.0), std::f32::consts::PI)
    } else {
        (
            euc_gameplay::harness::wp(x, 0.0, 1.0 + f64::from(RANGE)),
            0.0,
        )
    }
}

/// Shooters hold the trigger; targets strafe across their shooter's line, a leg each way.
fn script_for(i: usize, t: u64) -> &'static [&'static str] {
    if i.is_multiple_of(2) {
        if (FIRE_START..FIRE_END).contains(&t) {
            &["fire"]
        } else {
            &[]
        }
    } else if t < FIRE_END + 20 {
        // Starting from the middle of the swing.
        if ((t + LEG / 2) / LEG).is_multiple_of(2) {
            &["move_left"]
        } else {
            &["move_right"]
        }
    } else {
        &[]
    }
}

/// A shooter's look at its target as drawn this frame, `height` above its feet; a target's
/// look turns from side to side, by up to 0.7 rad, about its start yaw.
fn aim_at(world: &mut World, i: usize, height: f32) -> Option<(f32, f32)> {
    if i % 2 == 1 {
        let t = world.resource::<GameplayClock>()?.tick as f32;
        return Some((place(i).1 + 0.7 * (t * 0.07).sin(), 0.0));
    }
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()?;
    let lane = place(i + 1).0;
    let remote: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .collect();
    let target = remote
        .into_iter()
        .filter_map(|e| drawn_transform(world, e))
        .min_by(|a, b| {
            a.position
                .relative_to(lane)
                .length()
                .total_cmp(&b.position.relative_to(lane).length())
        })?;
    let point = target
        .position
        .offset(target.rotation.rotate(Vec3::new(0.0, height, 0.0)));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

fn aim_chest(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_at(world, i, CHEST_Y)
}

fn aim_head(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_at(world, i, HEAD_Y)
}

fn hitreg(players: usize, link: Link) -> Scene {
    Scene::with(players, link, false, setup())
}

fn setup() -> Setup {
    Setup {
        script: |_| &[],
        server: arm_server,
        client: arsenal,
        place: Some(place),
        script_for: Some(script_for),
        aim: Some(aim_chest),
        server_netcode: None,
        client_netcode: None,
    }
}

/// A client that draws remote players at least 80 ms back, so a strafing target is drawn
/// about 0.3 m from where it is simulated: a trace at the simulated pose would miss its head.
fn late_drawing() -> euc_netcode::NetcodeConfig {
    let mut config = euc_netcode::NetcodeConfig::default();
    config.interpolation.delay_min_ms = 80.0;
    config
}

/// Runs the script, gathering every verdict the server sent.
fn run(scene: &mut Scene) -> Vec<HitResolved> {
    scene.connect_and_own();
    let mut resolved = Vec::new();
    for _ in 0..SCRIPT + 60 {
        scene.frame();
        let w = scene.server_world.lock().unwrap();
        resolved.extend(w.read_events::<HitResolved>());
    }
    resolved
}

/// Each shooter's verdicts.
fn verdicts(scene: &Scene) -> Vec<VerdictCounts> {
    let w = scene.server_world.lock().unwrap();
    let lc = w.resource::<LagCompensator>().unwrap();
    (0..scene.clients.len())
        .step_by(2)
        .map(|i| {
            lc.connection_stats(scene.conn(i).unwrap())
                .unwrap()
                .verdicts
        })
        .collect()
}

/// Every shooter's shots reach the server claimed, the claims hit their strafing targets, and
/// the server's own trace in the shooter's view agrees with them on at least `min_agreement` of
/// the claims inside the rewind window. With `in_window`, every claim must be inside it.
fn check(scene: &Scene, resolved: &[HitResolved], min_agreement: f64, in_window: bool) {
    let all = verdicts(scene);
    for (k, v) in all.iter().enumerate() {
        eprintln!("shooter {}: {v:?} agreement {:?}", 2 * k, v.agreement());
        // 5 shots a second for 9 s.
        assert!(v.claims() >= 40, "shooter {}: {v:?}", 2 * k);
        assert_eq!(v.origin_mismatch, 0, "shooter {}: {v:?}", 2 * k);
        let hits = v.confirmed + v.adjusted + v.no_hit;
        assert!(
            hits as f64 >= 0.9 * (v.claims() - v.too_old - v.warmup) as f64,
            "shooter {} claimed too few hits: {v:?}",
            2 * k
        );
        if in_window {
            assert_eq!(v.too_old, 0, "shooter {}: {v:?}", 2 * k);
        }
        // Every claim matched a shot the server fired.
        assert_eq!(v.unmatched, 0, "shooter {}: {v:?}", 2 * k);
        if let Some(agreement) = v.agreement() {
            assert!(
                agreement >= min_agreement,
                "shooter {}: agreement {agreement} {v:?}",
                2 * k
            );
        }
    }
    // One event per judged claim, each shot judged once.
    let claims: u64 = all.iter().map(|v| v.claims()).sum();
    assert_eq!(resolved.len() as u64, claims);
    let mut keys: Vec<_> = resolved.iter().map(|r| (r.shooter, r.shot_seq)).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), resolved.len(), "a shot judged twice");
    let rewound = resolved.iter().filter(|r| r.rewind_ms > 0.0).count();
    assert!(
        rewound * 10 >= resolved.len() * 9,
        "{rewound} of {} rewound",
        resolved.len()
    );
    assert!(resolved
        .iter()
        .all(|r| !matches!(r.verdict, HitVerdict::Rejected(_)) || r.claim.target.is_some()));
}

/// The CI cut: two pairs on a clean 30 ms link, the targets strafing and turning.
#[test]
fn claims_agree_with_the_servers_rewound_trace() {
    let mut scene = hitreg(4, CLEAN);
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
}

/// Aimed at the head of a strafing, turning target, drawn 80 ms or more behind its newest state:
/// the head is a hit-zone child of the pawn, traced where it is drawn on the client and rewound
/// on the server, and every claim is confirmed in the head zone.
#[test]
fn a_strafing_head_is_hit_in_the_head_zone() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            aim: Some(aim_head),
            client_netcode: Some(late_drawing),
            ..setup()
        },
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let head = HitZone::Head as u8;
    let in_head = resolved
        .iter()
        .filter(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == head))
        .count();
    assert!(
        in_head >= 40 && in_head == resolved.len(),
        "{in_head} of {} confirmed in the head: {:?}",
        resolved.len(),
        resolved.iter().map(|r| r.verdict).collect::<Vec<_>>()
    );
}

/// NETC-07's sub-tick case: each shot's view time is the render tick the client drew, to a
/// sixteenth of a tick, so it falls between two recorded ticks and the server's view is
/// interpolated between them. Against a target drawn 80 ms back, strafing at walking speed and
/// turning, those shots are confirmed in the zone the client aimed at.
#[test]
fn a_shot_between_ticks_is_confirmed_in_its_zone() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            client_netcode: Some(late_drawing),
            ..setup()
        },
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let between: Vec<&HitResolved> = resolved
        .iter()
        .filter(|r| {
            let ticks = f64::from(r.rewind_ms) * 60.0 / 1000.0;
            (ticks - ticks.round()).abs() > 0.03
        })
        .collect();
    assert!(
        between.len() * 10 >= resolved.len() * 9,
        "{} of {} between ticks",
        between.len(),
        resolved.len()
    );
    let body = HitZone::Body as u8;
    assert!(between
        .iter()
        .all(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == body)));
}

/// 10% loss each way: a frame's claims ride in the next two input messages too, and each shot is
/// still judged once, against the copy that arrived.
#[test]
fn a_claim_sent_three_times_under_loss_is_judged_once() {
    let mut scene = hitreg(
        2,
        Link {
            latency_ms: 30.0,
            loss: 0.1,
        },
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let v = verdicts(&scene)[0];
    let w = scene.server_world.lock().unwrap();
    let c = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(scene.conn(0).unwrap())
        .unwrap();
    // Every firing step is one shot: judged once, or counted unclaimed (its frame lost three
    // times over, or synthesised).
    assert_eq!(v.claims() + v.unclaimed, c.shots, "{v:?} {c:?}");
    assert!(v.unclaimed * 20 <= c.shots, "{v:?} {c:?}");
}

/// The suite: 16 players, eight pairs, with 2% loss each way, at round trips of 60, 100 and
/// 150 ms. The view lag is the round trip plus the interpolation delay and the input lead
/// (about 6 ticks); the default 350 ms window (`netcode.server_rewind_ms`) covers all three.
#[test]
#[ignore = "16 players: run with --ignored"]
fn sixteen_players_hit_registration() {
    for latency_ms in [30.0, 50.0, 75.0] {
        let mut scene = hitreg(
            16,
            Link {
                latency_ms,
                loss: 0.02,
            },
        );
        let resolved = run(&mut scene);
        let window = scene
            .server_world
            .lock()
            .unwrap()
            .resource::<LagCompensator>()
            .unwrap()
            .config()
            .server_rewind_ms;
        eprintln!("one way {latency_ms} ms, window {window} ms:");
        check(&scene, &resolved, 0.99, true);
        let all = verdicts(&scene);
        let sum = |f: fn(&VerdictCounts) -> u64| all.iter().map(f).sum::<u64>();
        let agreed = sum(|v| v.confirmed + v.adjusted + v.misses);
        let judged = sum(|v| v.claims() - v.too_old - v.warmup + v.unmatched);
        let w = scene.server_world.lock().unwrap();
        let lc = w.resource::<LagCompensator>().unwrap();
        let lag = lc.lag_estimate(scene.conn(0).unwrap()).unwrap().0;
        eprintln!(
            "  {} claims, {} too old, {} warm-up, {} unmatched, {} unclaimed; agreement {:.4} over {judged}; view lag {lag:.2} ticks; mean rewind {:.1} ms",
            sum(VerdictCounts::claims),
            sum(|v| v.too_old),
            sum(|v| v.warmup),
            sum(|v| v.unmatched),
            sum(|v| v.unclaimed),
            agreed as f64 / judged.max(1) as f64,
            resolved.iter().map(|r| f64::from(r.rewind_ms)).sum::<f64>() / resolved.len() as f64,
        );
    }
}
