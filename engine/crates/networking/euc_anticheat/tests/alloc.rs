//! ACHT-04: a steady server tick allocates nothing in the anti-cheat. Sixty-four connections
//! send honest frames and their counters stay still; once every connection's state exists, the
//! scheduler, the input validator and the RPC counter allocate nothing. Nor does a flood tick
//! whose events the rate limit holds back. ACHT-03: nor does a steady visibility pass for 16
//! clients over a stable set of candidates, and since ECS-34 nor its gather, which reads the
//! tick's noises (four shots every tick) in place and keeps its frame where it is. Its own test
//! binary
//! without libtest's harness, so nothing else allocates on another thread while the counting
//! allocator counts.

use euc_anticheat::{
    AntiCheatServer, CaseBook, InputLimits, InputThresholds, InputValidator, MatchId,
    RpcRejectionCounter, RpcThresholds,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{InputFrame, InputSchema};
use euc_memory::CountingAllocator;
use euc_netcode::{InputBufferStats, ServerInputs};
use euc_platform::DeviceKind;
use euc_replication::{RpcRejectReason, RpcRejected, RpcRejections};
use euc_transport::ConnectionId;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

fn main() {
    let schema = InputSchema::new(&["fire"], &[("move.x", 8), ("move.y", 8)]).unwrap();
    let limits = InputLimits {
        sticks: vec![("move.x".into(), "move.y".into())],
        max_stick_view_rad_per_s: Some(6.0),
        ..InputLimits::default()
    };
    let mut ac = AntiCheatServer::new(MatchId(1), 60, 1.0, CaseBook::default());
    ac.register_validator(Box::new(
        InputValidator::new(limits, InputThresholds::default(), &schema).unwrap(),
    ));
    ac.register_validator(Box::new(RpcRejectionCounter::new(RpcThresholds::default())));
    let conns: Vec<ConnectionId> = (1..=64).map(ConnectionId).collect();
    let mut world = World::new(WorldDesc::default());
    let mut inputs = ServerInputs::default();
    for &c in &conns {
        let mut f = InputFrame::new(0, 2);
        f.device_kind = DeviceKind::Gamepad;
        f.axes[0] = 0.5;
        inputs.by_connection.insert(c, f);
        inputs.stats.insert(c, InputBufferStats::default());
    }
    world.insert_resource(inputs);
    // A refusal from each, once, so the RPC counter holds every connection.
    let mut rejections = RpcRejections::default();
    for &c in &conns {
        rejections.record(RpcRejected {
            from: c,
            rpc: "game::Reload",
            reason: RpcRejectReason::Invalid("slot 3 is empty"),
            disconnected: false,
        });
    }
    world.insert_resource(rejections);
    let mut tick = 0u64;
    let mut step = |world: &mut World, ac: &mut AntiCheatServer| {
        tick += 1;
        let inputs = world.resource_mut::<ServerInputs>().unwrap();
        inputs.tick = tick;
        for (i, f) in inputs.by_connection.values_mut().enumerate() {
            f.tick = tick;
            f.view.yaw = (tick as f32 * 0.02 + i as f32).sin();
        }
        ac.tick(world, tick, &conns)
    };
    // The first ticks make each connection's state and the warm-up passes.
    for _ in 0..600 {
        step(&mut world, &mut ac);
    }
    ac.take_events();
    let before = allocations();
    for _ in 0..1200 {
        let report = step(&mut world, &mut ac);
        assert_eq!(report.ran, 2);
        assert_eq!(report.reported, 0);
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "a steady tick allocated {allocated} times");
    // A flood: connection 1 floods netcode's input buffer at transport's cap every tick. The
    // first tick's event passes the rate limit and makes its entry; the ones it holds back for
    // the rest of the interval allocate nothing.
    let flood = |world: &mut World, n: u64| {
        let inputs = world.resource_mut::<ServerInputs>().unwrap();
        inputs.stats.get_mut(&ConnectionId(1)).unwrap().flooded = n * 8188;
    };
    flood(&mut world, 1);
    let first = step(&mut world, &mut ac);
    assert_eq!(first.events, 1, "the flood is filed");
    ac.take_events();
    let before = allocations();
    for n in 2..50 {
        flood(&mut world, n);
        let report = step(&mut world, &mut ac);
        assert_eq!((report.events, report.suppressed), (0, 1), "held back");
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "a flood tick allocated {allocated} times");
    visibility();
    println!("anticheat alloc: a steady tick for 64 connections allocates nothing, nor a flood tick the rate limit holds, nor a steady visibility pass for 16 clients with its gather of four shots a tick");
}

/// 16 pawns, each a client's, scattered behind a field of walls; every client's pass over the
/// other 15, repeated once the per-client state is made.
fn visibility() {
    use euc_anticheat::{
        visibility_gather, VisibilityCounters, VisibilityPolicy, VisibilityState, VisibilityTuning,
    };
    use euc_math::{DVec3, Vec3, WorldPos};
    use euc_netcode::{MovementEnvelope, ServerMotion, ServerRecord, ValidationLimits};
    use euc_physics::{
        Collider, LayerMask, PhysicsPlugin, PhysicsWorldDesc, RigidBody, ShapeRef, WorldTransform,
    };
    use euc_replication::{
        ClientView, NetClassDesc, NetEntity, Owner, RelevancyCandidate, RelevancyPolicy,
        RelevancyVerdicts, ReplicationRegistry, ViewPoint,
    };
    use std::sync::Arc;

    let wp = |x: f64, z: f64| WorldPos(DVec3::new(x, 0.0, z));
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        tick_hz: 60,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 100.0)).unwrap();
    let reg = b.finish(&mut world).unwrap();
    let pawn = reg.class("pawn").unwrap();
    let mut limits = ValidationLimits::new(60);
    limits.set_movement(&[(
        0,
        MovementEnvelope {
            max_horizontal_mps: 6.5,
            max_up_mps: 5.0,
            max_down_mps: 50.0,
            max_accel_mps2: 100.0,
            step_up_m: 0.45,
            snap_down_m: 0.3,
            jump_apex_m: 1.1,
        },
    )]);
    world.insert_resource(limits);
    for i in 0..6 {
        let x = 8.0 + 12.0 * f64::from(i);
        let z = if i % 2 == 0 { -16.0 } else { 16.0 };
        let e = world.spawn();
        world
            .insert(e, WorldTransform::at(WorldPos(DVec3::new(x, 1.5, z))))
            .unwrap();
        world
            .insert(
                e,
                Collider::new(ShapeRef::cuboid(Vec3::new(0.5, 1.5, 14.0))),
            )
            .unwrap();
        world.insert(e, RigidBody::fixed()).unwrap();
    }
    let mut record = ServerRecord::default();
    let mut pawns = Vec::new();
    for i in 0..16u32 {
        let e = world.spawn();
        let feet = wp(f64::from(i) * 5.0, -20.0 + 2.5 * f64::from(i));
        world.insert(e, Owner(ConnectionId(i + 1))).unwrap();
        world
            .insert(
                e,
                ServerMotion {
                    tick: 0,
                    feet,
                    mode: 0,
                    eye_height_m: 1.6,
                    view_side_m: 0.0,
                    noise_radius_m: 0.0,
                    discontinuity_tick: None,
                    pushed: euc_math::DVec3::default(),
                },
            )
            .unwrap();
        record.add_pawn(e);
        pawns.push((NetEntity::new(i + 10, 0).unwrap(), e, feet));
    }
    world.insert_resource(record);
    let counters = Arc::new(VisibilityCounters::default());
    let policy = VisibilityPolicy::new(
        vec![pawn],
        Vec::new(),
        LayerMask::ALL,
        VisibilityTuning {
            hearing_m: 0.0,
            ..VisibilityTuning::default()
        },
        Arc::clone(&counters),
    );
    let mut clients: Vec<(
        ConnectionId,
        WorldPos,
        Vec<RelevancyCandidate>,
        RelevancyVerdicts,
        VisibilityState,
    )> = pawns
        .iter()
        .enumerate()
        .map(|(i, &(_, _, feet))| {
            let eye = WorldPos(DVec3::new(feet.0.x, 1.6, feet.0.z));
            let cands: Vec<RelevancyCandidate> = pawns
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, &(net, e, at))| RelevancyCandidate::new(net, pawn, e, at, Some(eye)))
                .collect();
            let out = RelevancyVerdicts::new(cands.len());
            (
                ConnectionId(i as u32 + 1),
                eye,
                cands,
                out,
                VisibilityState::default(),
            )
        })
        .collect();
    // Four pawns fire every tick: noises the gather reads each tick (sent the tick before).
    let shooters: Vec<_> = pawns.iter().take(4).map(|&(_, e, at)| (e, at)).collect();
    let mut pass = |world: &mut World, count: bool| -> u64 {
        for &(e, at) in &shooters {
            world.send_event(euc_audio_types::GameplayLoudness {
                pos: at,
                radius_m: 0.5,
                kind: euc_audio_types::LoudnessKind::Gunshot,
                source: Some(e),
                tick: 0,
            });
        }
        world.run_schedule();
        // Physics publishes its scene query once a step, for its first reader (gameplay's
        // movement, on a real server); that is physics' allocation, not the policy's.
        drop(
            world
                .resource::<euc_physics::PhysicsWorld>()
                .unwrap()
                .query(),
        );
        let before = allocations();
        visibility_gather(world);
        for (conn, eye, cands, out, state) in clients.iter_mut() {
            let view = ClientView::new(
                *conn,
                Some(ViewPoint {
                    position: *eye,
                    direction: Vec3::new(1.0, 0.0, 0.0),
                }),
                None,
                &[],
            );
            policy.filter(&view, world, cands, out, state);
        }
        if count {
            allocations() - before
        } else {
            0
        }
    };
    for _ in 0..120 {
        pass(&mut world, false);
    }
    let mut allocated = 0;
    for _ in 0..600 {
        allocated += pass(&mut world, true);
    }
    assert!(
        counters.drops() > 0 && counters.rays() > 0,
        "the pass judges"
    );
    assert_eq!(
        allocated, 0,
        "a steady visibility pass allocated {allocated} times"
    );
}
