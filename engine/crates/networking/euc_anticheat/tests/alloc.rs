//! ACHT-04: a steady server tick allocates nothing in the anti-cheat. Sixty-four connections
//! send honest frames and their counters stay still; once every connection's state exists, the
//! scheduler, the input validator and the RPC counter allocate nothing. Its own test binary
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
    println!("anticheat alloc: a steady tick for 64 connections allocates nothing");
}
