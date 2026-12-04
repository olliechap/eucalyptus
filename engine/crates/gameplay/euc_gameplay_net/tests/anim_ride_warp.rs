//! ANIM-26: replicated mounts and predicted warps in a full session. A rider the server seats
//! arrives seated on every client (`NetRiderSeat`); a predicted pawn's warp (`NetMotionWarp`)
//! bends its root motion inside `gameplay_net.anim_predict` on both sides, so a networked vault
//! with a warp predicts bit for bit and a correction re-simulates the same warp.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use euc_animation::{
    AnimGraphInstance, MotionWarp, Placement, RiderSeat, SocketAttach, WarpTarget,
};
use euc_ecs::{Entity, Resource, With, Without, World};
use euc_gameplay::{
    request_dismount, spawn_player, start_mount, ControllerKind, MountSeat, Mountable,
    MovementParams, PawnInput, PlayerId, RidePhase,
};
use euc_gameplay_net::{
    make_networked, NetAnim, NetAnimLibrary, NetAnimMotion, NetAnimStats, NetMotionWarp, NetPawn,
    NetRiderSeat, NetSide,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_netcode::{Predicted, Prediction, PredictionContext};
use euc_physics::WorldTransform;
use euc_replication::{NetEntity, NetId, ReplicationRegistry};

// ----- Mounts -----

/// The server's bot rider and its mount.
#[derive(Clone, Copy)]
struct Cast {
    rider: Entity,
    mount: Entity,
}

impl Resource for Cast {}

/// The mount's seat: the biped's `spine`, a joint, 0.1 m up.
const SEAT_JOINT: u16 = 8;

fn ride_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = net_pawn_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
    let class = reg.class("pawn").unwrap();
    let at = |x: f64| WorldPos(DVec3::new(x, 0.0, 3.0));
    let mut bot = |id: u64, x: f64| {
        let (_, pawn) = spawn_player(
            world,
            PlayerId(id),
            ControllerKind::Bot,
            MovementParams::default(),
            at(x),
            0.0,
        )
        .unwrap();
        make_networked(world, pawn, class).unwrap();
        world
            .insert(pawn, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
        pawn
    };
    let rider = bot(20, -4.0);
    let mount = bot(21, -2.0);
    let mut seat = MountSeat::new("spine");
    seat.offset.translation = Vec3::new(0.0, 0.1, 0.0);
    let mut mountable = Mountable::new(
        vec![seat],
        vec![Vec3::new(1.5, 0.0, 0.0), Vec3::new(-1.5, 0.0, 0.0)],
    );
    mountable.seat_blend_s = 0.1;
    world.insert(mount, mountable).unwrap();
    world.insert_resource(Cast { rider, mount });
}

fn ride_client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![net_pawn_graph()]));
}

/// The client entity with `id`.
fn by_net_id(world: &mut World, id: NetEntity) -> Option<Entity> {
    world
        .query::<(Entity, &NetId)>()
        .iter(world)
        .find(|(_, n)| n.0 == id)
        .map(|(e, _)| e)
}

/// The test's claim: a remote client sees a rider seated on the right mount and seat within one
/// snapshot. The server seats its bot rider on the bot mount (`start_mount`, no montage); on the
/// frame the client first holds the rider's `NetRiderSeat` (the first snapshot that carries it)
/// the rider has the `RiderSeat` naming the client's copy of the mount and the same joint, with
/// the server's offset and blend, and `anim.mounts` has put it on that seat by the next frames.
/// A dismount on the server takes the seat off the client the same way.
#[test]
fn a_remote_client_seats_a_rider_within_one_snapshot() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            anim: true,
            server: ride_server,
            client: ride_client,
            script: |_| &[],
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(30);
    let (cast, ids) = {
        let mut s = scene.server_world.lock().unwrap();
        let cast = *s.resource::<Cast>().unwrap();
        let ids = (
            s.get::<NetId>(cast.rider).unwrap().0,
            s.get::<NetId>(cast.mount).unwrap().0,
        );
        assert_eq!(
            start_mount(&mut s, cast.rider, cast.mount),
            Ok(RidePhase::Seated)
        );
        assert!(s.get::<RiderSeat>(cast.rider).is_some());
        (cast, ids)
    };
    let (rider, mount) = {
        let mut w = scene.clients[0].world.lock().unwrap();
        (
            by_net_id(&mut w, ids.0).unwrap(),
            by_net_id(&mut w, ids.1).unwrap(),
        )
    };
    assert!(scene.clients[0]
        .world
        .lock()
        .unwrap()
        .get::<RiderSeat>(rider)
        .is_none());
    // The frames until the client holds the mirror, and the seat on that frame.
    let mut arrived = None;
    for frame in 1..=30 {
        scene.frame();
        let w = scene.clients[0].world.lock().unwrap();
        if let Some(net) = w.get::<NetRiderSeat>(rider).copied() {
            arrived = Some((frame, net, w.get::<RiderSeat>(rider).cloned()));
            break;
        }
    }
    let (frame, net, seat) = arrived.expect("the seat never reached the client");
    let server_net = *scene
        .server_world
        .lock()
        .unwrap()
        .get::<NetRiderSeat>(cast.rider)
        .unwrap();
    println!("seated on the client {frame} frames after the server seated the rider");
    assert_eq!(net, server_net);
    assert_eq!(net.mount, ids.1);
    // CLEAN is 30 ms one way: two ticks of latency, and the snapshot of the seating tick.
    assert!(frame <= 4, "{frame} frames");
    let seat = seat.expect("the snapshot that carried the seat did not seat the rider");
    assert_eq!(seat.mount, mount, "seated on another entity");
    assert_eq!(seat.seat, SocketAttach::Joint(SEAT_JOINT));
    assert_eq!(seat.offset.translation, Vec3::new(0.0, 0.1, 0.0));
    assert_eq!(seat.blend_s, 0.1);
    // After the ease, the client's rider sits on the client's mount's spine, as the server's
    // sits on the server's.
    scene.frames(30);
    let place = |w: &World, rider: Entity, mount: Entity| {
        let seat = w.get::<RiderSeat>(rider).unwrap();
        assert!(seat.seated());
        let at = euc_animation::seat_placement(w, mount, &seat.seat, &seat.offset).unwrap();
        let t = w.get::<WorldTransform>(rider).unwrap();
        let p = euc_animation::placement_of(w, rider);
        (at.position.relative_to(p.position).length(), t.position)
    };
    let (client_err, client_at) = place(&scene.clients[0].world.lock().unwrap(), rider, mount);
    let (server_err, server_at) =
        place(&scene.server_world.lock().unwrap(), cast.rider, cast.mount);
    println!(
        "client {client_err} m from its seat, server {server_err} m; {} m apart",
        client_at.relative_to(server_at).length()
    );
    assert!(client_err < 1e-3 && server_err < 1e-3);
    assert!(client_at.relative_to(server_at).length() < 0.02);
    // Off again: the mirror goes, and the client's rider stands up.
    {
        let mut s = scene.server_world.lock().unwrap();
        request_dismount(&mut s, cast.rider, None).unwrap();
    }
    scene.frames(6);
    let s = scene.server_world.lock().unwrap();
    assert!(s.get::<NetRiderSeat>(cast.rider).is_none());
    drop(s);
    let w = scene.clients[0].world.lock().unwrap();
    assert!(w.get::<NetRiderSeat>(rider).is_none());
    assert!(w.get::<RiderSeat>(rider).is_none());
}

// ----- Predicted warps -----

/// Where the vault lands: 2.6 m along the lunge (0.6 m farther than authored) and 0.3 m to the
/// side, in the pawn's model frame at the start, turned 0.3 rad past the lunge's own turn.
const LANDING: Vec3 = Vec3::new(0.3, 0.0, 2.6);
/// The root-motion graph's `lunge` turns 0.5 rad (`LUNGE_TURN_RAD`).
const TURN: f32 = 0.5 + 0.3;
const WINDOW: [f32; 2] = [0.1, 0.8];

/// Each side's owned pawn after every tick `gameplay_net.anim_predict` stepped (a re-simulated
/// tick overwrites its first prediction).
#[derive(Default)]
struct WarpLog {
    rows: BTreeMap<u64, Row>,
    last_resim: Option<u64>,
}

type Row = (NetAnim, NetAnimMotion, Option<NetMotionWarp>, NetPawn);

impl Resource for WarpLog {}

fn owned(world: &mut World) -> Option<Entity> {
    let mut v: Vec<Entity> = world
        .query_filtered::<Entity, (With<Predicted>, With<NetAnimMotion>)>()
        .iter(world)
        .collect();
    v.sort_unstable_by_key(|e| e.to_bits());
    v.first().copied()
}

/// The vault from input, before the physics step: `reload` held with nothing on the slot starts
/// the `lunge` and its warp, the target from the pawn's predicted mirror, so a re-simulation
/// starts the same warp on the same tick. Then the record, after `gameplay_net.anim_predict`.
fn vault(p: &mut Prediction, _side: NetSide) {
    p.add_system(
        "test.vault_from_input",
        |world: &mut World, cx: &PredictionContext<'_>| {
            // A re-simulated tick starts from the tick before as netcode restored it, the
            // server's state on the first one: that is recorded for the tick before, which no
            // re-simulation records again.
            if !cx.first_time_predicted && cx.tick > 0 {
                record(world, cx.tick - 1, false);
            }
            let Some(e) = owned(world) else {
                return;
            };
            let reload = world
                .get::<PawnInput>(e)
                .is_some_and(|i| i.0.actions.reload);
            let Some(pawn) = world.get::<NetPawn>(e).copied() else {
                return;
            };
            let Some(inst) = world.get_mut::<AnimGraphInstance>(e) else {
                return;
            };
            if !reload || inst.montage("body").is_some() || !inst.graph().is_networked() {
                return;
            }
            inst.play_montage("lunge").unwrap();
            let start = Placement::new(pawn.feet(), pawn.rotation());
            let warp = MotionWarp::new(
                "lunge",
                WINDOW,
                WarpTarget {
                    position: start.to_world(LANDING),
                    yaw: Some(pawn.yaw + TURN),
                },
            );
            let net = NetMotionWarp::capture(&warp, inst.graph()).unwrap();
            world.insert(e, net).unwrap();
        },
    );
    p.add_after_physics(
        "test.warp_record",
        |world: &mut World, cx: &PredictionContext<'_>| {
            record(world, cx.tick, !cx.first_time_predicted);
        },
    );
}

/// Records the owned pawn's row at `tick`.
fn record(world: &mut World, tick: u64, resimulated: bool) {
    let row = owned(world).and_then(|e| {
        Some((
            *world.get::<NetAnim>(e)?,
            *world.get::<NetAnimMotion>(e)?,
            world.get::<NetMotionWarp>(e).copied(),
            *world.get::<NetPawn>(e)?,
        ))
    });
    let mut log = world.remove_resource::<WarpLog>().unwrap_or_default();
    if let Some(row) = row {
        log.rows.insert(tick, row);
    }
    if resimulated {
        log.last_resim = log.last_resim.max(Some(tick));
    }
    world.insert_resource(log);
}

fn warp_server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = net_pawn_root_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

fn warp_client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![net_pawn_root_graph()]));
}

/// Standing still, a vault at 200 and another at 400.
fn vault_script(t: u64) -> &'static [&'static str] {
    match t {
        200..204 | 400..404 => &["reload"],
        _ => &[],
    }
}

fn warp_setup() -> Setup {
    Setup {
        anim: true,
        server: warp_server,
        client: warp_client,
        script: vault_script,
        anim_predict: Some(vault),
        ..Setup::pawn()
    }
}

fn log_of(world: &mut World) -> WarpLog {
    world.remove_resource::<WarpLog>().unwrap_or_default()
}

/// Ticks after the client starts predicting its pawn's animation in which it may differ from
/// the server (the hand-over's one correction), as in `tests/anim_predict.rs`.
const HAND_OVER_TICKS: u64 = 6;

fn start_of(log: &WarpLog) -> u64 {
    log.rows.keys().next().copied().unwrap_or(0)
}

/// Each vault in a log: its warp, and how far the pawn ended from the target, metres and
/// radians, one tick after the window's last warped tick (the next pawn step applies it).
fn landings(log: &WarpLog) -> Vec<(NetMotionWarp, f32, f32)> {
    let mut out = Vec::new();
    let mut last: Option<NetMotionWarp> = None;
    for (tick, row) in &log.rows {
        match (last, row.2.filter(|w| w.active)) {
            (Some(w), None) => {
                // This tick stepped the window's end and removed the warp; the next pawn step
                // lands it.
                if let Some(next) = log.rows.get(&(tick + 1)) {
                    let target = w.target();
                    let at = next.3.feet().relative_to(target.position).length();
                    let yaw = (next.3.yaw - target.yaw.unwrap()).rem_euclid(std::f32::consts::TAU);
                    let yaw = yaw.min(std::f32::consts::TAU - yaw);
                    out.push((w, at, yaw));
                }
                last = None;
            }
            (_, Some(w)) => last = Some(w),
            (None, None) => {}
        }
    }
    out
}

/// The test's claim, clean link: a networked vault with a warp predicts bit for bit. Every tick
/// after the hand-over the owner's animation mirrors, warp and pawn equal the server's, no tick
/// after it is re-simulated, both vaults warp for their whole window and land on their targets.
#[test]
fn a_networked_vault_with_a_warp_predicts_bit_for_bit() {
    let mut scene = Scene::with(1, CLEAN, false, warp_setup());
    run_script(&mut scene);
    let server = log_of(&mut scene.server_world.lock().unwrap());
    let client = log_of(&mut scene.clients[0].world.lock().unwrap());
    let start = start_of(&client) + HAND_OVER_TICKS;
    let (mut compared, mut warped) = (0, 0);
    for (tick, c) in client.rows.range(start..) {
        let Some(s) = server.rows.get(tick) else {
            continue;
        };
        assert_eq!(c, s, "tick {tick}: the owner's vault is not the server's");
        compared += 1;
        warped += usize::from(c.2.is_some_and(|w| w.active));
    }
    let lands = landings(&server);
    println!("{compared} ticks compared, {warped} warped; server landings {lands:?}");
    assert!(compared >= 500, "{compared}");
    assert_eq!(lands.len(), 2, "two vaults");
    // The window is 0.7 s of clip from the montage's first tick: about 48 warped ticks each.
    assert!(warped >= 90, "{warped} warped ticks");
    for (w, at, yaw) in &lands {
        assert!(*at < 0.01, "{at} m off {w:?}");
        assert!(*yaw < 0.01, "{yaw} rad off");
    }
    assert_eq!(landings(&client).len(), 2);
    assert!(scene.rollbacks(0) <= 1, "a clean link rolled back");
    assert!(
        client.last_resim.is_none_or(|t| t < start),
        "re-simulated tick {:?} after the hand-over",
        client.last_resim
    );
}

/// `NetMotionWarp` is owner-only: with two clients vaulting, the server steps a warp on both
/// pawns and each client holds one on its own pawn only, never on the other client's.
#[test]
fn a_warp_reaches_only_its_owner() {
    let mut scene = Scene::with(2, CLEAN, false, warp_setup());
    run_script(&mut scene);
    {
        let mut w = scene.server_world.lock().unwrap();
        let held: Vec<bool> = w
            .query_filtered::<Option<&NetMotionWarp>, With<NetPawn>>()
            .iter(&w)
            .map(|m| m.is_some())
            .collect();
        assert_eq!(held, [true, true], "the server steps both warps");
    }
    for (i, client) in scene.clients.iter().enumerate() {
        let mut w = client.world.lock().unwrap();
        let own = w
            .query_filtered::<Option<&NetMotionWarp>, (With<NetPawn>, With<Predicted>)>()
            .iter(&w)
            .filter(|m| m.is_some())
            .count();
        let others: Vec<bool> = w
            .query_filtered::<Option<&NetMotionWarp>, (With<NetPawn>, Without<Predicted>)>()
            .iter(&w)
            .map(|m| m.is_some())
            .collect();
        assert_eq!(own, 1, "client {i} holds its own pawn's warp");
        assert_eq!(others, [false], "client {i} holds the other client's warp");
    }
}

/// The test's claim, under loss: with 10% loss, 60 ms of latency and the server moving the pawn
/// 4.5 cm sideways in the middle of the first vault (a correction mid-warp), the owner rolls
/// back and re-simulates the same warp (its `NetMotionWarp` is in the restored state): after
/// the re-simulation its mirrors, warp and pawn equal the server's at every confirmed tick but
/// those between the push and the correction; both sides land each vault on its target, and
/// the drawn pawn never steps further in a frame than the server's pawn steps in a tick plus
/// 1 cm (no pop).
#[test]
fn a_networked_vault_corrects_without_a_pop_under_loss() {
    let mut scene = Scene::with(
        1,
        Link {
            latency_ms: 60.0,
            loss: 0.1,
        },
        false,
        warp_setup(),
    );
    scene.connect_and_own();
    let pawn = scene.pawns[0];
    let own = scene.own_pawn(0).unwrap();
    let mut pushed = false;
    // The server's tick the push lands on.
    let mut push_tick = 0;
    let mut drawn: Vec<WorldPos> = Vec::new();
    for _ in 0..SCRIPT + 60 {
        scene.frame();
        if !pushed {
            let mut s = scene.server_world.lock().unwrap();
            let mid = s
                .get::<AnimGraphInstance>(pawn)
                .and_then(|i| i.montage_time("lunge"))
                .is_some_and(|t| t > 0.3)
                && s.get::<NetMotionWarp>(pawn).is_some_and(|w| w.active);
            if mid {
                let mut n = *s.get::<NetPawn>(pawn).unwrap();
                n.x += 0.04;
                n.z -= 0.02;
                s.insert(pawn, n).unwrap();
                pushed = true;
                push_tick = s
                    .resource::<WarpLog>()
                    .and_then(|l| l.rows.keys().next_back().copied())
                    .unwrap()
                    + 1;
            }
        }
        let w = scene.clients[0].world.lock().unwrap();
        if let Some(t) = euc_physics::drawn_transform(&w, own) {
            drawn.push(t.position);
        }
    }
    assert!(pushed, "the vault never reached its middle");
    let server = log_of(&mut scene.server_world.lock().unwrap());
    let mut client = log_of(&mut scene.clients[0].world.lock().unwrap());
    let stats = scene.clients[0]
        .world
        .lock()
        .unwrap()
        .resource::<NetAnimStats>()
        .copied()
        .unwrap();
    let rollbacks = scene.rollbacks(0);
    println!("{rollbacks} rollbacks, {stats:?}");
    assert!(rollbacks >= 2, "the push forced no correction");
    assert!(stats.corrections >= 1, "{stats:?}");
    // The newest ticks may not be confirmed yet.
    let newest = *client.rows.keys().last().unwrap();
    client.rows.retain(|t, _| *t + 30 < newest);
    let start = start_of(&client) + HAND_OVER_TICKS;
    let (mut compared, mut missed) = (0, Vec::new());
    for (tick, c) in client.rows.range(start..) {
        let Some(s) = server.rows.get(tick) else {
            continue;
        };
        if c == s {
            compared += 1;
        } else {
            // Only the ticks from the push to the correction may keep their first prediction:
            // netcode corrects from the newest server state it holds, so the ticks before it
            // are never re-simulated (the round trip, the lead and any lost snapshots).
            assert!(
                (push_tick..push_tick + 16).contains(tick),
                "tick {tick} (push at {push_tick}): after re-simulation {c:?} against {s:?}"
            );
            missed.push(*tick);
        }
    }
    println!("{compared} ticks equal; never corrected: {missed:?} (push at {push_tick})");
    assert!(compared > 400, "{compared}");
    let (sl, cl) = (landings(&server), landings(&client));
    println!("server landings {sl:?}");
    assert_eq!(sl.len(), 2);
    assert_eq!(cl.len(), 2);
    for (w, at, yaw) in &sl {
        assert!(*at < 0.01, "{at} m off {w:?}");
        assert!(*yaw < 0.01, "{yaw} rad off");
    }
    // No pop: the largest step the pawn takes in a tick on the server, against the drawn
    // pawn's largest step in a frame on the client.
    let step = |a: WorldPos, b: WorldPos| b.relative_to(a).length();
    let server_max = server
        .rows
        .values()
        .zip(server.rows.values().skip(1))
        .map(|(a, b)| step(a.3.feet(), b.3.feet()))
        .fold(0.0f32, f32::max);
    let drawn_max = drawn
        .windows(2)
        .map(|w| step(w[0], w[1]))
        .fold(0.0f32, f32::max);
    println!("largest step: server {server_max} m a tick, drawn {drawn_max} m a frame");
    assert!(drawn_max <= server_max + 0.01, "a pop of {drawn_max} m");
}
