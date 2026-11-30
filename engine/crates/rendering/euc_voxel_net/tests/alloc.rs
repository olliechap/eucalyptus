//! VOX-08d (R9) and VOX-12: with a synced field and nothing to send, the server's drain and
//! flush (whose first step is the sync pass, VOX-12's merge-walk) and a client's follow allocate
//! nothing, and a resync flood is drained without growing anything. Its own test binary without
//! libtest's harness, so nothing else allocates on another thread while the counting allocator
//! counts. The replication cores allocate on their own; only the voxel stages are counted.

mod common;

use common::*;
use euc_memory::CountingAllocator;
use euc_replication::RpcInbox;
use euc_voxel_net::{apply_requests, flush_voxel_server, VoxelFollowSystem, VoxelResync};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const TICKS: u64 = 300;

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// Allocations of `f`.
fn counted(f: impl FnOnce()) -> u64 {
    let before = allocations();
    f();
    allocations() - before
}

fn main() {
    let mut s = Session::new(2);
    s.sync_all(300);
    // Some edits first, so every buffer has been used once.
    s.clients[0]
        .request(&[set(2, 2, 9), set(40, 40, 9)])
        .unwrap();
    s.settle();
    s.flush = false;
    s.schedule = false;
    let mut follow = VoxelFollowSystem::new(&mut s.clients[1].world);
    // Warm up: a tick of each stage.
    s.step();
    apply_requests(&mut s.server.world);
    flush_voxel_server(&mut s.server.core, &mut s.server.world, s.tick + 1);
    follow.run(&mut s.clients[1].world);

    let (mut drain, mut flush, mut client) = (0, 0, 0);
    for _ in 0..TICKS {
        s.step();
        let tick = s.tick + 1;
        let server = &mut s.server;
        drain += counted(|| apply_requests(&mut server.world));
        flush += counted(|| flush_voxel_server(&mut server.core, &mut server.world, tick));
        let world = &mut s.clients[1].world;
        client += counted(|| follow.run(world));
    }
    assert!(s.clients.iter().all(Client::all_synced));
    assert_eq!(drain, 0, "an idle drain allocated");
    assert_eq!(flush, 0, "an idle flush (the sync pass) allocated");
    assert_eq!(client, 0, "an idle follow allocated");

    // A resync flood: two a second for ten seconds, each drained and counted on the tick it
    // arrives; the drain allocates nothing and the server's rows do not grow.
    s.flush = true;
    let rows = s.server.voxel().connection_rows();
    let (mut sent, mut flood) = (0u64, 0u64);
    for _ in 0..600 {
        let rpc = VoxelResync {
            field: ID,
            region_x: 0,
            region_y: 0,
            have: 0,
        };
        sent += u64::from(s.clients[0].core.send_rpc(rpc).is_ok());
        s.step();
        let server = &mut s.server;
        flood += counted(|| apply_requests(&mut server.world));
        assert!(
            server
                .world
                .resource::<RpcInbox<VoxelResync>>()
                .is_some_and(RpcInbox::is_empty),
            "drained on the tick it arrived"
        );
        assert!(server.voxel().connection_rows() <= rows);
    }
    s.run(5);
    assert_eq!(flood, 0, "draining the resyncs allocated");
    assert_eq!(s.server.voxel().stats().resyncs, sent);
    println!(
        "alloc ok: {TICKS} idle ticks allocate nothing in the drain, the flush and the follow; \
         {sent} resyncs drained"
    );
}
