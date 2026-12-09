//! VOX-08d (R9) and VOX-12: with a synced field and nothing to send, the server's drain and
//! flush (whose first step is the sync pass, VOX-12's merge-walk) and a client's follow allocate
//! nothing, and a resync flood is drained without growing anything. VOX-08e (E5): a flush where
//! a catch-up waits allocates nothing and a page sent allocates a fixed number of times; a
//! follow tick with an assembly in flight and no new page, and one with a full buffer, allocate
//! nothing. Its own test binary without
//! libtest's harness, so nothing else allocates on another thread while the counting allocator
//! counts. The replication cores allocate on their own; only the voxel stages are counted.

mod common;

use common::*;
use euc_memory::CountingAllocator;
use euc_replication::RpcInbox;
use euc_voxel_data::encode_chunk_edits;
use euc_voxel_net::{
    apply_requests, flush_voxel_server, follow_arrivals, follow_state, read_voxel_keyframe_record,
    NetEdits, NetPage, ReplayRegionSeed, VoxelEditBatch, VoxelFollow, VoxelFollowState,
    VoxelFollowSystem, VoxelNetParams, VoxelRegionPage, VoxelResync, MAX_SEED_HELD_BYTES,
};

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
    let setup = Setup {
        params: VoxelNetParams {
            catchup_kbps: 2,
            pixels_per_s: 1 << 20,
            ..VoxelNetParams::default()
        },
        ..Setup::default()
    };
    let mut s = Session::with(2, setup);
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
    let (waits, pages, per_page) = paging(&mut s);
    let (in_flight, full) = assembly(&mut s);
    let (empties, regions, held, live) = keyframe_seed();
    println!(
        "alloc ok: {TICKS} idle ticks allocate nothing in the drain, the flush and the follow; \
         {sent} resyncs drained; {waits} waiting flushes allocate nothing and {pages} pages \
         allocate {per_page} each; {in_flight} follow ticks with an assembly in flight and \
         {full} with a full buffer allocate nothing; {empties} empty keyframe pages refused \
         growing nothing, and {regions} crafted regions seeded to {held} bytes charged and \
         {live} live before the bound refused the next"
    );
}

/// VOX-16: the replay keyframe sink's bound. A keyframe of empty pages, each of a new region,
/// is refused at its first page and grows nothing; one of the shortest one-page regions, each
/// new, is read until the charged bound refuses one, and what the seed then holds, counted by
/// the allocator, is within what it charged and so within `MAX_SEED_HELD_BYTES`. The records
/// are made as the crafted file's would be; the sink reads them one at a time as a seek does.
fn keyframe_seed() -> (u64, u64, u64, u64) {
    const PAGE_HEADER: usize = 14;
    // Region `k` is field 0 at (k >> 16, k & 0xffff), so the keys come in ascending order:
    // the order that leaves B-tree nodes emptiest and costs the most per region (C1 of the
    // security review).
    fn page(region: u32, len: usize) -> Vec<u8> {
        let mut r = vec![1u8, 0];
        r.extend_from_slice(&((region >> 16) as u16).to_le_bytes());
        r.extend_from_slice(&(region as u16).to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        r.extend_from_slice(&0u16.to_le_bytes());
        r.extend_from_slice(&1u16.to_le_bytes());
        r.resize(PAGE_HEADER + len, 0);
        r
    }
    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let tick = 7;
    read_voxel_keyframe_record(&mut world, tick, &[0]).unwrap();
    let held = |world: &euc_ecs::World| world.resource::<ReplayRegionSeed>().unwrap().held();

    let before = GLOBAL.report().live_bytes;
    let mut empties = 0;
    for region in 0..200_000u32 {
        let refused = read_voxel_keyframe_record(&mut world, tick, &page(region, 0));
        assert!(refused.is_err(), "an empty page was read");
        empties += 1;
    }
    assert_eq!(held(&world), 0);
    assert_eq!(world.resource::<ReplayRegionSeed>().unwrap().regions(), 0);
    let grown = GLOBAL.report().live_bytes.saturating_sub(before);
    assert!(
        grown < 4096,
        "refused pages grew the client by {grown} bytes"
    );

    let before = GLOBAL.report().live_bytes;
    let mut regions = 0u64;
    let shortest = euc_voxel_data::CHUNK_EDITS_MIN_BYTES;
    while read_voxel_keyframe_record(&mut world, tick, &page(regions as u32, shortest)).is_ok() {
        regions += 1;
    }
    let charged = held(&world);
    let live = GLOBAL.report().live_bytes.saturating_sub(before);
    assert!(regions > 0);
    assert!(charged <= MAX_SEED_HELD_BYTES, "{charged}");
    assert!(
        live <= charged as u64,
        "the seed holds {live} bytes but charged {charged}"
    );
    (empties, regions, charged as u64, live)
}

/// A joiner's multi-page catch-up of a scattered region: counts each flush, and gives the
/// flushes where the catch-up waited, the pages sent and the allocations a page.
fn paging(s: &mut Session) -> (u64, u64, u64) {
    s.flush = true;
    s.schedule = true;
    for k in (0..1_600u32).step_by(16) {
        let edits: Vec<_> = (k..k + 16)
            .map(|j| set((j * 7) % 32, (j * 7 / 32) % 32, 1 + (j % 13) as u16))
            .collect();
        while s.clients[0].request(&edits).is_err() {
            s.step();
        }
        s.step();
    }
    s.settle();
    let late = s.join();
    s.connect_all();
    let conn = s.conn(late).unwrap();
    while s.server.voxel().catch_up(conn).is_none() {
        s.step();
    }
    s.flush = false;
    let (mut waits, mut pages, mut per_page) = (0u64, 0u64, None);
    while s.server.voxel().catch_up(conn).is_some() {
        s.step();
        let tick = s.tick + 1;
        let before = s.server.voxel().stats().clone();
        let server = &mut s.server;
        let n = counted(|| flush_voxel_server(&mut server.core, &mut server.world, tick));
        let after = s.server.voxel().stats().clone();
        if after.catchups_started != before.catchups_started {
            continue;
        }
        match after.pages_sent - before.pages_sent {
            0 => {
                assert_eq!(n, 0, "a flush where the catch-up waits allocated");
                waits += 1;
            }
            1 => {
                let k = *per_page.get_or_insert(n);
                assert_eq!(n, k, "a page sent allocates a fixed number of times");
                pages += 1;
            }
            m => panic!("{m} pages in one flush at this rate"),
        }
    }
    s.flush = true;
    assert!(waits > 0 && pages > 1, "{waits} waits, {pages} pages");
    (waits, pages, per_page.unwrap_or(0))
}

/// Client 1 assembles a fake two-page catch-up of [0, 0] fed straight to its follow: ticks with
/// no new page, then batches past the buffer's bound, then ticks with the buffer full.
fn assembly(s: &mut Session) -> (u64, u64) {
    let server_seq = s.server.voxel().seq(ID, [0, 0]).unwrap();
    let region = s.server.chunks().region([0, 0, SIDE, SIDE]).unwrap();
    let bytes = encode_chunk_edits(&region, &s.server.chunks().region_edits(&region)).unwrap();
    let seq = server_seq + 10;
    let page = |k: u16, b: &[u8]| VoxelRegionPage {
        field: ID,
        region_x: 0,
        region_y: 0,
        seq,
        page: k,
        pages: 2,
        bytes: NetPage(b.to_vec()),
    };
    let first = page(0, &bytes[..bytes.len() / 2]);
    let world = &mut s.clients[1].world;
    let mut follow = VoxelFollowSystem::new(world);
    follow_arrivals(&mut follow, world, &[first], &[]);
    assert!(matches!(
        follow_state(world, ID, [0, 0]),
        Ok(VoxelFollowState::Assembling { .. })
    ));
    let in_flight = TICKS;
    let mut n = 0;
    for _ in 0..in_flight {
        n += counted(|| follow_arrivals(&mut follow, world, &[], &[]));
    }
    assert_eq!(n, 0, "a follow tick with an assembly in flight allocated");
    // Batches with no edits, so cloning one into the inbox allocates nothing; each is charged its
    // message bytes, so enough of them pass the bound.
    let batch = |k: u32| VoxelEditBatch {
        field: ID,
        region_x: 0,
        region_y: 0,
        seq: seq + k,
        edits: NetEdits(Vec::new()),
    };
    let overflows = |w: &euc_ecs::World| {
        w.resource::<VoxelFollow>()
            .unwrap()
            .stats()
            .buffer_overflows
    };
    let group: Vec<_> = (1..=4_096).map(batch).collect();
    let mut k = 4_096;
    while overflows(world) == 0 {
        follow_arrivals(&mut follow, world, &[], &group);
        k += 4_096;
        assert!(k < 4 << 20, "the buffer never filled");
    }
    let full = TICKS;
    let more: Vec<_> = (k..k + 64).map(batch).collect();
    follow_arrivals(&mut follow, world, &[], &more);
    let mut n = 0;
    for _ in 0..full {
        n += counted(|| follow_arrivals(&mut follow, world, &[], &more));
    }
    assert_eq!(n, 0, "a follow tick with a full buffer allocated");
    (in_flight, full)
}
