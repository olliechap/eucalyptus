//! NETC-06: hit registration. Pairs of players face each other 8 m apart across the course's
//! open floor: in each pair a shooter stands still with an over-the-shoulder aim rig (every
//! networked pawn has one) and fires a hitscan rifle with no spread or recoil at the chest of its
//! target as the shooter's client draws it, while the target strafes from side to side. Each
//! shot's hit claim goes to the server with the frame that fired it; the server traces the shot
//! itself in the world rewound to the shooter's view and judges the claim.
//!
//! The 16-player suite is ignored for its run time:
//!
//! ```text
//! cargo test -p euc_gameplay_net --test hitreg -- --ignored --nocapture
//! ```

mod common;

use common::*;
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::{eye_of, look_angles_to, CombatPlugin, TagRegistry, TagTable};
use euc_gameplay_net::{make_networked_weapon, NetPawn};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{
    HitResolved, HitVerdict, LagCompensator, NetcodeConfig, Predicted, VerdictCounts,
};
use euc_physics::drawn_transform;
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

/// A shooter's look at the chest of its target as drawn this frame.
fn aim(world: &mut World, i: usize) -> Option<(f32, f32)> {
    if i % 2 == 1 {
        return None;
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
        .filter_map(|e| Some(drawn_transform(world, e)?.position))
        .min_by(|a, b| {
            a.relative_to(lane)
                .length()
                .total_cmp(&b.relative_to(lane).length())
        })?;
    let point = target.offset(Vec3::new(0.0, 1.2, 0.0));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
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
        aim: Some(aim),
        server_netcode: None,
    }
}

/// The server's rewind window raised to 400 ms (physics keeps 32 ticks, 533 ms).
fn wide_window() -> NetcodeConfig {
    let mut config = NetcodeConfig::default();
    config.lag_compensation.max_rewind_ms = 400;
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
            hits as f64 >= 0.9 * (v.claims() - v.too_old) as f64,
            "shooter {} claimed too few hits: {v:?}",
            2 * k
        );
        if in_window {
            assert_eq!(v.too_old, 0, "shooter {}: {v:?}", 2 * k);
        }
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

/// The CI cut: two pairs on a clean 30 ms link.
#[test]
fn claims_agree_with_the_servers_rewound_trace() {
    let mut scene = hitreg(4, CLEAN);
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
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

/// The suite: 16 players, eight pairs, with 2% loss each way. The view lag is the round trip,
/// the interpolation delay and the input lead: about 12 ticks (200 ms) at a 60 ms round trip, so
/// the default 250 ms window covers round trips up to about 80 ms. Past that the claims beyond
/// the window are rejected `TooOld` and counted apart, and agreement is measured over the claims
/// inside it. With the server's window raised to 400 ms, a 150 ms round trip is covered whole.
#[test]
#[ignore = "16 players: run with --ignored"]
fn sixteen_players_hit_registration() {
    type Window = Option<fn() -> NetcodeConfig>;
    let runs: [(f32, Window, bool); 4] = [
        (30.0, None, true),
        (50.0, None, false),
        (75.0, None, false),
        (75.0, Some(wide_window), true),
    ];
    for (latency_ms, server_netcode, in_window) in runs {
        let mut scene = Scene::with(
            16,
            Link {
                latency_ms,
                loss: 0.02,
            },
            false,
            Setup {
                server_netcode,
                ..setup()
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
            .max_rewind_ms;
        eprintln!("one way {latency_ms} ms, window {window} ms:");
        check(&scene, &resolved, 0.99, in_window);
        let all = verdicts(&scene);
        let sum = |f: fn(&VerdictCounts) -> u64| all.iter().map(f).sum::<u64>();
        let (judged, agreed) = (
            sum(|v| v.claims() - v.too_old),
            sum(|v| v.confirmed + v.adjusted + v.misses),
        );
        let w = scene.server_world.lock().unwrap();
        let lc = w.resource::<LagCompensator>().unwrap();
        let lag = lc.lag_estimate(scene.conn(0).unwrap()).unwrap().0;
        eprintln!(
            "  {} claims, {} too old, {} unclaimed; agreement {:.4} over {judged}; view lag {lag:.2} ticks; mean rewind {:.1} ms",
            sum(VerdictCounts::claims),
            sum(|v| v.too_old),
            sum(|v| v.unclaimed),
            agreed as f64 / judged.max(1) as f64,
            resolved.iter().map(|r| f64::from(r.rewind_ms)).sum::<f64>() / resolved.len() as f64,
        );
    }
}
