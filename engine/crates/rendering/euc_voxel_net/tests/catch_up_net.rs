//! VOX-08e: catch-up and resync over loopback in spatial relevancy. A client that joins late,
//! re-enters a region, or misses a batch gets the region's chunk edits as one absolute catch-up,
//! encoded once at the region's seq, and then follows the live edits
//! (`plans/p4m-b17-vox08e-expansion.md`, `reviews/p4m-b17-vox08e-plan-ruling.md`).

mod common;

use common::*;
use euc_ecs::World;
use euc_replication::faults::{self, FaultKind, SendFault};
use euc_replication::{ReplicationConfig, MAX_QUEUED_RPCS};
use euc_transport::{ConnectionId, JitterModel, LinkModel, LossModel, NetConditioner};
use euc_voxel_data::{encode_chunk_edits, EditOp, EditShape, VoxelChunks, VoxelEdit};
use euc_voxel_net::{
    follow_arrivals, follow_state, page_message_bytes, NetEdits, NetPage, VoxelEditBatch,
    VoxelFollow, VoxelFollowState, VoxelFollowSystem, VoxelNetError, VoxelNetParams,
    VoxelRegionPage, CATCHUP_QUEUE_WATERMARK, CATCHUP_SLOW_FACTOR, CATCHUP_STALL_SECONDS,
    MAX_ASSEMBLY_BUFFER_BYTES, MAX_CATCHUP_BYTES_HELD, MAX_PAGE_BYTES, RESYNC_RETRY_SECONDS,
};

/// xorshift64*: deterministic, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u32 {
        (self.next() % n) as u32
    }
}

const ALL: [[u16; 2]; 6] = [[0, 0], [1, 0], [2, 0], [0, 1], [1, 1], [2, 1]];

fn rect(x: u32, y: u32, w: u32, h: u32, op: EditOp) -> VoxelEdit {
    VoxelEdit {
        shape: EditShape::Rect { rect: [x, y, w, h] },
        op,
    }
}

/// Every pixel of region `r` (32 × 32) raised by `by`, and painted: a full catch-up.
fn fill(r: [u16; 2], by: i16) -> Vec<VoxelEdit> {
    let (x, y) = (u32::from(r[0]) * SIDE, u32::from(r[1]) * SIDE);
    vec![
        rect(x, y, SIDE, SIDE, EditOp::Raise(by)),
        rect(x, y, SIDE, SIDE, EditOp::Paint([by as u8, 7, 9, 255])),
    ]
}

/// One pixel of region `r` set to `h`.
fn dot(r: [u16; 2], k: u32, h: u16) -> VoxelEdit {
    set(
        u32::from(r[0]) * SIDE + k % SIDE,
        u32::from(r[1]) * SIDE + (k / SIDE) % SIDE,
        h,
    )
}

/// FNV-1a 64 of every chunk's bytes.
fn field_hash(c: &VoxelChunks) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for k in c.chunks() {
        for b in c.chunk_bytes(k) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

fn assert_same(a: &VoxelChunks, b: &VoxelChunks, what: &str) {
    for c in a.chunks() {
        assert_eq!(a.chunk_bytes(c), b.chunk_bytes(c), "{what}: chunk {c:?}");
        assert_eq!(a.chunk_edits(c), b.chunk_edits(c), "{what}: chunk {c:?}");
    }
    assert!(same_field(a, b), "{what}: heights or texels");
    assert_eq!(field_hash(a), field_hash(b), "{what}: field hash");
}

/// Whether client `i` and the server agree on every region the client views: the server holds
/// it synced, the client `Synced` at the server's seq.
fn agrees(s: &Session, i: usize) -> bool {
    let Some(conn) = s.conn(i) else {
        return false;
    };
    let v = s.server.voxel();
    s.clients[i].regions().into_iter().all(|r| {
        v.is_synced(conn, ID, r)
            && s.clients[i].state(r).ok()
                == v.seq(ID, r).map(|seq| VoxelFollowState::Synced { seq })
    })
}

/// Sends `edits` from client `i`, stepping while its pixel bucket or RPC rate is short.
fn push(s: &mut Session, i: usize, edits: &[VoxelEdit]) {
    for _ in 0..600 {
        match s.clients[i].request(edits) {
            Ok(()) => return,
            Err(VoxelNetError::Budget | VoxelNetError::Replication(_)) => s.step(),
            Err(e) => panic!("request refused: {e:?}"),
        }
    }
    panic!("the request never went");
}

/// Steps until nothing waits and every client agrees with the server, at most `ticks`.
fn converge(s: &mut Session, ticks: u64) {
    s.settle();
    let quiet = |s: &Session| {
        (0..s.clients.len()).all(|i| agrees(s, i)) && s.server.voxel().waiting_batches() == 0
    };
    // A request still in flight over a slow link can land after a quiet moment, so it must
    // stay quiet for a second.
    for _ in 0..ticks {
        if quiet(s) {
            s.run(60);
            if quiet(s) {
                return;
            }
        }
        s.step();
    }
    let states: Vec<_> = (0..s.clients.len())
        .map(|i| ALL.map(|r| s.clients[i].state(r).unwrap()))
        .collect();
    panic!("the clients did not converge: {states:?}");
}

fn assert_all_same(s: &Session) {
    for (i, c) in s.clients.iter().enumerate() {
        assert_same(s.server.chunks(), c.chunks(), &format!("client {i}"));
    }
}

/// A connected session with every region edited `rounds` times by client 0.
fn edited(clients: usize, rounds: i16) -> Session {
    let mut s = Session::new(clients);
    s.sync_all(300);
    for k in 1..=rounds {
        for r in ALL {
            push(&mut s, 0, &fill(r, k));
            s.run(4);
        }
    }
    s.settle();
    s
}

/// Fast edits and a slow catch-up, so a scattered region pages for several seconds.
fn slow_setup() -> Setup {
    let mut builder = builder();
    builder.register_rpc::<Wave>().unwrap();
    Setup {
        params: VoxelNetParams {
            catchup_kbps: 1,
            pixels_per_s: 1 << 20,
            ..VoxelNetParams::default()
        },
        builder,
        ..Setup::default()
    }
}

/// Client `i` sets `n` single pixels of region `r`, 16 a request: a region whose catch-up is
/// several pages.
fn scatter(s: &mut Session, i: usize, r: [u16; 2], n: u32) {
    for k in (0..n).step_by(16) {
        let edits: Vec<VoxelEdit> = (k..(k + 16).min(n))
            .map(|j| dot(r, j * 7, 1 + (j % 13) as u16))
            .collect();
        push(s, i, &edits);
        s.step();
    }
    s.settle();
}

/// Multicasts `Wave`s about region `r` until client `conn`'s RPC queue is full; the client must
/// be paused, so its reliable window fills first.
fn fill_queue(s: &mut Session, conn: ConnectionId, r: [u16; 2]) {
    let about = s
        .server
        .core
        .net_entity(s.server.voxel().region_entity(ID, r).unwrap())
        .unwrap();
    let mut id = 0u16;
    while s.server.core.queued_rpcs(conn) < Some(MAX_QUEUED_RPCS) && id < 20_000 {
        for _ in 0..16 {
            let _ = s.server.core.multicast(about, Wave { id });
            id = id.wrapping_add(1);
        }
        s.step();
    }
    assert_eq!(s.server.core.queued_rpcs(conn), Some(MAX_QUEUED_RPCS));
}

fn page_of(seq: u32, page: u16, pages: u16, bytes: Vec<u8>) -> VoxelRegionPage {
    VoxelRegionPage {
        field: ID,
        region_x: 0,
        region_y: 0,
        seq,
        page,
        pages,
        bytes: NetPage(bytes),
    }
}

// R1's two cases, and the C4 same-send case.

#[test]
fn a_late_joiner_gets_the_regions_chunk_edits() {
    let mut s = Session::new(1);
    s.sync_all(300);
    let mut rng = Rng(7);
    for k in 0..200u32 {
        let r = ALL[rng.below(6) as usize];
        s.clients[0].request(&[dot(r, k, 1 + (k % 30) as u16)]).ok();
        s.run(2);
    }
    s.settle();
    let late = s.join();
    converge(&mut s, 3_000);
    assert_all_same(&s);
    let c = s.clients[late].follow().stats();
    assert!(c.catchups_loaded >= 6, "every region caught up: {c:?}");
    // Then 100 more edits followed live.
    for k in 0..100u32 {
        let r = ALL[rng.below(6) as usize];
        s.clients[late]
            .request(&[dot(r, k, 2 + (k % 20) as u16)])
            .ok();
        s.run(2);
    }
    converge(&mut s, 600);
    assert_all_same(&s);
    assert_eq!(s.clients[late].follow().stats().gaps, 0);
}

#[test]
fn a_join_spawn_edited_in_flight_converges() {
    // A joiner's regions spawn in a REPL-10 join batch encoded before its ack, so `edited` can
    // be stale: client 0 edits every region every few ticks while the joiner connects.
    let mut hits = 0;
    for offset in 0..6u64 {
        let mut s = Session::new(1);
        s.sync_all(300);
        let late = s.join();
        let mut k = 0u32;
        for t in 0..120u64 {
            if (t + offset) % 3 == 0 {
                let r = ALL[(t % 6) as usize];
                s.clients[0].request(&[dot(r, k, 1 + (k % 9) as u16)]).ok();
                k += 1;
            }
            s.step();
            // A region the joiner followed from the base while the server had it unsynced.
            if let Some(conn) = s.conn(late) {
                hits += ALL
                    .iter()
                    .filter(|&&r| {
                        matches!(
                            s.clients[late].state(r),
                            Ok(VoxelFollowState::Synced { .. })
                        ) && !s.server.voxel().is_synced(conn, ID, r)
                    })
                    .count();
            }
        }
        // The field goes quiet; the server's catch-ups bring the joiner to its state.
        converge(&mut s, 3_000);
        assert_all_same(&s);
        assert_eq!(s.clients[late].follow().stats().pages_refused, 0);
    }
    assert!(
        hits > 0,
        "no joiner followed a region the server held unsynced"
    );
}

/// A region leaves client 1's relevance with its `Despawn` held back, and comes back before the
/// despawn lands, with (`S > s`) or without (`S == s`) an edit while away.
fn held_despawn_reentry(edit_while_away: bool) -> Session {
    let mut s = edited(2, 1);
    let conn = s.conn(1).unwrap();
    faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000_000);
    s.clients[1].view = Some(far());
    s.run(200);
    let v = s.server.voxel();
    assert!(!v.is_synced(conn, ID, [0, 0]), "not reached while away");
    if edit_while_away {
        push(&mut s, 0, &fill([0, 0], 5));
        s.settle();
    }
    s.clients[1].view = Some(centre());
    s.run(10);
    faults::clear();
    converge(&mut s, 3_000);
    assert_all_same(&s);
    s
}

#[test]
fn a_held_despawn_reentry_converges() {
    let s = held_despawn_reentry(true);
    let c = s.clients[1].follow().stats();
    assert!(c.catchups_loaded >= 1, "{c:?}");
    assert_eq!((c.pages_refused, c.gaps), (0, 0));
    let s = held_despawn_reentry(false);
    let c = s.clients[1].follow().stats();
    assert!(
        c.pages_dropped > 0,
        "the same-seq pages dropped under R8: {c:?}"
    );
    assert_eq!((c.pages_refused, c.resyncs_sent, c.gaps), (0, 0, 0));
}

#[test]
fn a_page_at_or_below_the_seq_is_dropped_without_a_resync() {
    let mut s = edited(1, 1);
    let conn = s.conn(0).unwrap();
    // In and out of reach with no edit, for 10 s.
    for _ in 0..10 {
        faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000_000);
        s.clients[0].view = Some(far());
        s.run(30);
        s.clients[0].view = Some(centre());
        s.run(30);
        faults::clear();
    }
    converge(&mut s, 1_000);
    let c = s.clients[0].follow().stats();
    let v = s.server.voxel().stats();
    assert_eq!(c.resyncs_sent, 0);
    assert_eq!(v.resyncs_honoured, 0);
    assert_eq!(c.pages_refused, 0);
    assert_all_same(&s);
}

#[test]
fn a_region_spawned_with_its_first_batch_takes_edits_after_its_catch_up() {
    let mut hits = 0;
    for offset in 0..8u64 {
        let mut s = Session::new(2);
        s.clients[1].view = Some(far());
        s.connect_all();
        s.run(300);
        let conn = s.conn(1).unwrap();
        // Client 0 makes the first edit of region [1, 1] about when client 1 walks in.
        push(&mut s, 0, &[dot([1, 1], 3, 9)]);
        s.run(offset);
        s.clients[1].view = Some(centre());
        for _ in 0..20 {
            s.step();
            hits += usize::from(
                s.clients[1].state([1, 1]).ok() == Some(VoxelFollowState::Synced { seq: 1 })
                    && !s.server.voxel().is_synced(conn, ID, [1, 1]),
            );
        }
        converge(&mut s, 2_000);
        // Client 1's own edits there are taken.
        push(&mut s, 1, &[dot([1, 1], 40, 4)]);
        s.step();
        assert!(
            s.server.rejections().iter().all(|r| r.from != conn),
            "offset {offset}: refused after the catch-up"
        );
        converge(&mut s, 600);
        assert_all_same(&s);
    }
    assert!(hits > 0, "no offset sent the spawn with the first batch");
}

// Bad links.

fn bad_link(seed: u64) -> NetConditioner {
    let link = LinkModel {
        latency_ms: 80.0,
        jitter: JitterModel::Normal { sigma_ms: 15.0 },
        loss: LossModel::Random { p: 0.2 },
        ..LinkModel::default()
    };
    NetConditioner::symmetric(link, seed)
}

#[test]
fn two_clients_converge_over_a_bad_link() {
    for seed in 1..=8u64 {
        let mut s = Session::new(0);
        let builder = s.setup.builder.clone();
        let desc = s.setup.desc;
        for k in 0..2 {
            s.join_with(&builder, desc, chunks(), Some(bad_link(seed * 10 + k)));
        }
        s.connect_all();
        s.run(600);
        let mut rng = Rng(seed);
        for k in 0..120u32 {
            let i = (k % 2) as usize;
            let r = ALL[rng.below(6) as usize];
            s.clients[i].request(&[dot(r, k, 1 + (k % 30) as u16)]).ok();
            // About 4 requests a second each, half the limit: a loss burst holds a reliable
            // stream back and lands its requests together, and the server's bucket holds two
            // seconds of the limit, so a client at the limit can be refused by arrival bunching.
            s.run(8);
        }
        converge(&mut s, 6_000);
        assert_all_same(&s);
        // Honest clients are never refused, on any seed (V-T10).
        let v = s.server.voxel().stats();
        assert_eq!(v.rejected_total(euc_voxel_net::reasons::BUSY), 0);
        assert_eq!(v.rejected_total(euc_voxel_net::reasons::BUDGET), 0);
        let totals: u64 = s
            .server
            .world
            .resource::<euc_replication::RpcRejections>()
            .map(|r| {
                r.totals()
                    .values()
                    .map(|t| t.protocol + t.rate_limited + t.invalid)
                    .sum()
            })
            .unwrap_or(0);
        let all = s
            .server
            .world
            .resource::<euc_replication::RpcRejections>()
            .map(|r| format!("{:?}", r.totals()));
        assert_eq!(totals, 0, "seed {seed}: no Invalid or RateLimited: {all:?}");
    }
}

#[test]
fn two_clients_at_the_full_request_rate_converge_over_a_bad_link() {
    // #878 review note 1 (a): the half-rate case above, at the full rate. A loss burst holds
    // the reliable `events` stream back and lands its requests together against the server's
    // two-second bucket, so an honest client at its limit can be refused as `RateLimited`
    // (replication's WP on burst headroom). A refused request is a lost edit, never a
    // divergence: the clients still converge, nothing is `Invalid`, and the refusals stay few.
    let mut rate_limited = Vec::new();
    for seed in 1..=8u64 {
        let mut s = Session::new(0);
        let builder = s.setup.builder.clone();
        let desc = s.setup.desc;
        for k in 0..2 {
            s.join_with(&builder, desc, chunks(), Some(bad_link(seed * 10 + k)));
        }
        s.connect_all();
        s.run(600);
        let mut rng = Rng(seed);
        let mut sent = 0u64;
        for k in 0..240u32 {
            let i = (k % 2) as usize;
            let r = ALL[rng.below(6) as usize];
            sent += u64::from(
                s.clients[i]
                    .request(&[dot(r, k, 1 + (k % 30) as u16)])
                    .is_ok(),
            );
            // About 7.5 requests a second each: the client's own limit (8) lets them all go.
            s.run(4);
        }
        converge(&mut s, 6_000);
        assert_all_same(&s);
        let v = s.server.voxel().stats();
        assert_eq!(v.rejected_total(euc_voxel_net::reasons::BUSY), 0);
        assert_eq!(v.rejected_total(euc_voxel_net::reasons::BUDGET), 0);
        let (protocol, limited, invalid) = s
            .server
            .world
            .resource::<euc_replication::RpcRejections>()
            .map(|r| {
                r.totals().values().fold((0, 0, 0), |(p, l, i), t| {
                    (p + t.protocol, l + t.rate_limited, i + t.invalid)
                })
            })
            .unwrap_or((0, 0, 0));
        assert_eq!(
            (protocol, invalid),
            (0, 0),
            "seed {seed}: no Protocol or Invalid"
        );
        assert!(
            limited * 10 <= sent,
            "seed {seed}: {limited} of {sent} refused as RateLimited"
        );
        rate_limited.push(limited);
    }
    println!("RateLimited at the full rate over 20% loss, seeds 1 to 8: {rate_limited:?}");
}

// Relevance.

#[test]
fn a_region_entering_relevance_mid_edit_converges() {
    let mut s = Session::new(2);
    s.clients[1].view = Some(view_at(-200.0, 32.0));
    s.connect_all();
    s.run(300);
    // Client 0 edits region [0, 0] every tick while client 1 walks in from the west.
    for t in 0..240u32 {
        s.clients[0]
            .request(&[dot([0, 0], t, 1 + (t % 20) as u16)])
            .ok();
        let x = -200.0 + f64::from(t);
        s.clients[1].view = Some(view_at(x.min(16.0), 32.0));
        s.step();
    }
    s.clients[1].view = Some(centre());
    converge(&mut s, 3_000);
    assert_all_same(&s);
    let c = s.clients[1].follow().stats();
    assert!(c.catchups_loaded >= 1, "{c:?}");
}

#[test]
fn leaving_and_reentering_a_region_catches_up_again() {
    let mut s = edited(2, 1);
    s.clients[1].view = Some(far());
    s.run(300);
    push(&mut s, 0, &fill([2, 1], 3));
    s.settle();
    s.clients[1].view = Some(centre());
    converge(&mut s, 3_000);
    assert_all_same(&s);
    assert!(s.clients[1].follow().stats().catchups_loaded >= 2);
}

#[test]
fn a_region_relevant_before_its_spawn_converges() {
    let mut s = edited(1, 2);
    let late = s.join();
    // Its spawns are held back for a while, so its view reaches regions it has no proxy for.
    s.run(5);
    if let Some(conn) = s.conn(late) {
        faults::inject(conn, FaultKind::SpawnBatch, SendFault::Blocked, 20);
        faults::inject(conn, FaultKind::Spawn, SendFault::Blocked, 20);
    }
    converge(&mut s, 3_000);
    faults::clear();
    assert_all_same(&s);
}

#[test]
fn the_hysteresis_edge_converges() {
    let mut s = edited(2, 1);
    // Back and forth over the edge of [2, 1]'s radius (1.1 r) inside the despawn grace.
    let edge = 80.0 + 16.0 + f64::from(RADIUS);
    for k in 0..40u32 {
        let x = if k % 2 == 0 { edge - 2.0 } else { edge + 4.0 };
        s.clients[1].view = Some(view_at(x, 48.0));
        if k % 5 == 0 {
            s.clients[0]
                .request(&[dot([2, 1], k, 3 + k as u16 % 5)])
                .ok();
        }
        s.run(15);
    }
    s.clients[1].view = Some(centre());
    converge(&mut s, 3_000);
    assert_all_same(&s);
}

// Drops and gaps.

#[test]
fn a_dropped_multicast_resyncs_the_region() {
    let mut s = edited(2, 1);
    // A gap the next batch shows: the server's seq jumps past what client 1 holds.
    let seq = s.server.voxel().seq(ID, [0, 0]).unwrap();
    s.server.voxel_mut().force_seq(ID, [0, 0], seq + 3);
    push(&mut s, 0, &[dot([0, 0], 1, 8)]);
    s.settle();
    converge(&mut s, 3_000);
    assert_all_same(&s);
    let c = s.clients[1].follow().stats();
    assert!(c.gaps >= 1 && c.resyncs_sent >= 1, "{c:?}");
    assert!(s.server.voxel().stats().resyncs_honoured >= 1);
}

#[test]
fn a_batch_is_never_applied_past_a_gap() {
    let mut s = edited(1, 1);
    let seq = s.server.voxel().seq(ID, [1, 0]).unwrap();
    s.server.voxel_mut().force_seq(ID, [1, 0], seq + 2);
    s.resyncs = false;
    push(&mut s, 0, &[dot([1, 0], 5, 29)]);
    s.settle();
    let c = &s.clients[0];
    assert_eq!(c.state([1, 0]).unwrap(), VoxelFollowState::Unsynced);
    let (x, y) = (i64::from(SIDE) + 5, 0);
    assert_ne!(
        c.chunks().field().get(x, y),
        Some(29),
        "not applied past the gap"
    );
    s.resyncs = true;
    converge(&mut s, 3_000);
    assert_all_same(&s);
}

/// A game's multicast, to fill client 1's queue.
#[euc_replication::rpc(multicast, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct Wave {
    pub id: u16,
}

#[test]
fn a_dropped_last_batch_converges() {
    // G3: client 1 stalls, its queue fills, the last batch of a run is dropped for it, and the
    // field goes quiet. The server unsyncs it at the next flush and catches it up.
    let mut builder = builder();
    builder.register_rpc::<Wave>().unwrap();
    let setup = Setup {
        builder,
        ..Setup::default()
    };
    let mut s = Session::with(2, setup);
    s.sync_all(300);
    for r in ALL {
        push(&mut s, 0, &fill(r, 1));
        s.run(4);
    }
    s.settle();
    let conn = s.conn(1).unwrap();
    s.clients[1].paused = true;
    fill_queue(&mut s, conn, [0, 0]);
    push(&mut s, 0, &[dot([0, 0], 2, 17)]);
    s.run(10);
    assert!(s.server.voxel().stats().unsynced_on_full_queue > 0);
    s.clients[1].paused = false;
    converge(&mut s, 3_000);
    assert_all_same(&s);
}

#[test]
fn a_dropped_last_batch_during_a_catch_up_converges() {
    // #878 review C1: the batches above a catch-up's seq go to the client's buffer while its
    // region is not synced. Client `late` stops reading mid-catch-up, its queue fills, and the
    // last batch for the region is dropped for it; it reads again inside the stall time, and
    // no edit follows. The server abandons that catch-up and starts a fresh one, so the client
    // ends at the server's seq, not one below it.
    let mut s = Session::with(1, slow_setup());
    s.sync_all(300);
    scatter(&mut s, 0, [0, 0], 1_600);
    let late = s.join();
    s.connect_all();
    let conn = s.conn(late).unwrap();
    for _ in 0..600 {
        if s.server.voxel().catch_up(conn).is_some() {
            break;
        }
        s.step();
    }
    let (_, region, _, next, pages) = s.server.voxel().catch_up(conn).expect("a catch-up");
    assert_eq!(region, [0, 0]);
    assert!(next + 2 < pages, "still paging: {next} of {pages}");
    let start = s.tick;
    s.clients[late].paused = true;
    fill_queue(&mut s, conn, [0, 0]);
    // The last edit of the region, while the queue is full.
    push(&mut s, 0, &[dot([0, 0], 3, 21)]);
    s.run(4);
    let v = s.server.voxel().stats();
    assert!(
        s.tick - start < CATCHUP_STALL_SECONDS * u64::from(HZ),
        "released inside the stall time"
    );
    assert_eq!(v.catchups_stalled, 0, "{v:?}");
    assert!(v.catchups_unsynced_on_full_queue >= 1, "{v:?}");
    s.clients[late].paused = false;
    converge(&mut s, 12_000);
    assert_all_same(&s);
    assert!(agrees(&s, late));
    let seq = s.server.voxel().seq(ID, [0, 0]);
    assert_eq!(
        s.clients[late].state([0, 0]).ok(),
        seq.map(|seq| VoxelFollowState::Synced { seq })
    );
}

#[test]
fn a_buffer_overflow_resyncs() {
    // At the constant's cap (G4). No fixture link carries 4 MiB of batches inside one catch-up,
    // so the test plays the server through the follow's arrival entry: page 0 of a two-page
    // catch-up of [0, 0], then batches above its seq until the buffer passes the cap, then the
    // last page.
    let mut s = Session::new(1);
    s.sync_all(300);
    // An edited region: an unedited one has no catch-up to resync with.
    push(&mut s, 0, &[dot([0, 0], 1, 4)]);
    s.settle();
    let s0 = s.server.voxel().seq(ID, [0, 0]).unwrap();
    let region = s.server.chunks().region([0, 0, SIDE, SIDE]).unwrap();
    let bytes = encode_chunk_edits(&region, &s.server.chunks().region_edits(&region)).unwrap();
    let half = bytes.len() / 2;
    let seq = s0 + 10;
    let page = |k: u16, b: &[u8]| page_of(seq, k, 2, b.to_vec());
    let world = &mut s.clients[0].world;
    let mut system = VoxelFollowSystem::new(world);
    follow_arrivals(&mut system, world, &[page(0, &bytes[..half])], &[]);
    assert!(matches!(
        follow_state(world, ID, [0, 0]),
        Ok(VoxelFollowState::Assembling { .. })
    ));
    let stats = |w: &World| *w.resource::<VoxelFollow>().unwrap().stats();
    let mut next = seq;
    let mut sent = 0u64;
    while stats(world).buffer_overflows == 0 && sent < 200_000 {
        let batches: Vec<VoxelEditBatch> = (0..256)
            .map(|_| {
                next += 1;
                VoxelEditBatch {
                    field: ID,
                    region_x: 0,
                    region_y: 0,
                    seq: next,
                    edits: NetEdits((0..16).map(|k| dot([0, 0], next * 16 + k, 3)).collect()),
                }
            })
            .collect();
        sent += batches.len() as u64;
        follow_arrivals(&mut system, world, &[], &batches);
    }
    let c = stats(world);
    assert_eq!(
        c.buffer_overflows, 1,
        "the buffer passed {MAX_ASSEMBLY_BUFFER_BYTES} bytes"
    );
    assert!(c.buffered * 300 > MAX_ASSEMBLY_BUFFER_BYTES, "{c:?}");
    // The assembly still finishes, then the region is `Unsynced` with its resync armed.
    follow_arrivals(&mut system, world, &[page(1, &bytes[half..])], &[]);
    let c = stats(world);
    assert_eq!((c.catchups_loaded, c.pages_refused), (1, 0), "{c:?}");
    assert_eq!(
        follow_state(world, ID, [0, 0]).unwrap(),
        VoxelFollowState::Unsynced
    );
    converge(&mut s, 3_000);
    assert_all_same(&s);
    let c = s.clients[0].follow().stats();
    assert!(c.resyncs_sent >= 1, "{c:?}");
}

// Resync and pacing.

#[test]
fn resync_is_rate_limited_and_costs_only_the_sender() {
    let mut s = edited(2, 1);
    let before = s.server.voxel().stats().page_bytes;
    let mut sent = 0u64;
    for _ in 0..600 {
        sent += u64::from(
            s.clients[0]
                .core
                .send_rpc(euc_voxel_net::VoxelResync {
                    field: ID,
                    region_x: 0,
                    region_y: 0,
                    have: 0,
                })
                .is_ok(),
        );
        s.step();
    }
    let v = s.server.voxel().stats();
    assert!((19..=22).contains(&sent), "2 a second for 10 s: {sent}");
    assert_eq!(v.resyncs, sent);
    assert_eq!(v.resyncs, v.resyncs_honoured + v.resyncs_ignored);
    assert!(v.resyncs_honoured >= 1 && v.resyncs_ignored >= 1, "{v:?}");
    // Client 1 got no page.
    let c1 = s.clients[1].follow().stats();
    assert_eq!(
        (c1.catchups_loaded, c1.pages_dropped, c1.pages_refused),
        (0, 0, 0),
        "{c1:?}"
    );
    assert!(v.page_bytes > before);
    converge(&mut s, 2_000);
    assert_all_same(&s);
}

#[test]
fn a_refused_resync_is_sent_again() {
    // #878 review C3: client 1 sees a gap and sends its resync, which the server refuses (as
    // replication would refuse one as `RateLimited`). Nothing else would bring the region back:
    // it is `Unsynced` for the client and synced on the server. The client asks again
    // RESYNC_RETRY_SECONDS later, and the region converges.
    let mut s = edited(2, 1);
    let seq = s.server.voxel().seq(ID, [0, 0]).unwrap();
    s.server.voxel_mut().force_seq(ID, [0, 0], seq + 3);
    s.drop_resyncs = 1;
    push(&mut s, 0, &[dot([0, 0], 1, 8)]);
    s.settle();
    let start = s.tick;
    converge(&mut s, 3_000);
    assert_all_same(&s);
    assert_eq!(s.drop_resyncs, 0, "the first resync was dropped");
    let c = s.clients[1].follow().stats();
    assert!(c.gaps >= 1 && c.resyncs_retried >= 1, "{c:?}");
    assert!(
        s.tick - start >= RESYNC_RETRY_SECONDS * u64::from(HZ),
        "the retry waited its time"
    );
    assert!(s.server.voxel().stats().resyncs_honoured >= 1);
    // Once synced, the region stops asking.
    let sent = s.clients[1].follow().stats().resyncs_sent;
    s.run(RESYNC_RETRY_SECONDS * u64::from(HZ) * 3);
    assert_eq!(s.clients[1].follow().stats().resyncs_sent, sent);
}

#[test]
fn a_catch_up_stays_within_its_budget_share() {
    for budget in [64u16, 8] {
        let mut config = ReplicationConfig::default();
        config.budget_kbps_avg = budget;
        config.budget_kbps_peak = budget.max(16);
        let setup = Setup {
            config,
            ..Setup::default()
        };
        let mut s = Session::with(1, setup);
        s.sync_all(600);
        for r in ALL {
            push(&mut s, 0, &fill(r, 1));
            s.run(10);
        }
        s.settle();
        let v = s.server.voxel();
        let (e, c) = (v.edits_kbps(), v.catchup_kbps());
        assert!(e + c <= u32::from(budget) / 2, "budget {budget}: {e} + {c}");
        s.join();
        s.connect_all();
        let start = s.server.voxel().stats().page_bytes;
        let ticks = 600u64;
        s.run(ticks);
        let bytes = s.server.voxel().stats().page_bytes - start;
        let bound =
            u64::from(c) * 1024 * ticks / u64::from(HZ) + page_message_bytes(MAX_PAGE_BYTES);
        assert!(bytes <= bound, "budget {budget}: {bytes} over {bound}");
        println!(
            "budget {budget} KB/s: edits {e} KB/s, catch-up {c} KB/s, {} page bytes a second",
            bytes * u64::from(HZ) / ticks
        );
        converge(&mut s, 12_000);
    }
    // The defaults' sum is half the default budget.
    let p = VoxelNetParams::default();
    assert!(
        p.edits_kbps + p.catchup_kbps
            <= u32::from(ReplicationConfig::default().budget_kbps_avg) / 2
    );
}

#[test]
fn a_stalled_client_never_fills_its_rpc_queue() {
    // E3: pages are queued only while the client's queue is under the watermark, and a full
    // queue makes them wait, never skip.
    let mut s = Session::with(1, slow_setup());
    s.sync_all(300);
    scatter(&mut s, 0, [0, 0], 1_600);
    let late = s.join();
    s.connect_all();
    let conn = s.conn(late).unwrap();
    while s.server.voxel().catch_up(conn).is_none() {
        s.step();
    }
    let about = s
        .server
        .core
        .net_entity(s.server.voxel().region_entity(ID, [1, 0]).unwrap())
        .unwrap();
    s.clients[late].paused = true;
    let (mut worst, mut held_back, mut id) = (0, 0, 0u16);
    for _ in 0..1_200 {
        if held_back >= 60 {
            break;
        }
        for _ in 0..16 {
            let _ = s.server.core.multicast(about, Wave { id });
            id = id.wrapping_add(1);
        }
        let queued = s.server.core.queued_rpcs(conn).unwrap_or(0);
        let pages = s.server.voxel().stats().pages_sent;
        s.step();
        worst = worst.max(queued);
        if queued >= CATCHUP_QUEUE_WATERMARK {
            assert_eq!(
                s.server.voxel().stats().pages_sent,
                pages,
                "a page queued with {queued} waiting"
            );
            held_back += 1;
        }
    }
    assert!(
        held_back > 0,
        "the queue never reached the watermark: {worst}"
    );
    s.clients[late].paused = false;
    converge(&mut s, 12_000);
    assert_all_same(&s);
    assert_eq!(s.clients[late].follow().stats().pages_refused, 0);
}

#[test]
fn a_stalled_client_holds_no_catch_up_bytes() {
    let mut s = Session::with(1, slow_setup());
    s.sync_all(300);
    scatter(&mut s, 0, [0, 0], 1_600);
    let late = s.join();
    s.connect_all();
    let conn = s.conn(late).unwrap();
    for _ in 0..600 {
        if s.server.voxel().catch_up(conn).is_some() {
            break;
        }
        s.step();
    }
    let (_, _, _, next, pages) = s.server.voxel().catch_up(conn).expect("a catch-up started");
    assert!(next < pages, "still paging: {next} of {pages}");
    // The client stops reading; its queue fills past the watermark, so no page goes.
    s.clients[late].paused = true;
    fill_queue(&mut s, conn, [1, 0]);
    s.run(CATCHUP_STALL_SECONDS * u64::from(HZ) + 60);
    assert_eq!(
        s.server.voxel().catchup_bytes_held(),
        0,
        "abandoned on the stall"
    );
    assert!(s.server.voxel().stats().catchups_stalled >= 1);
    s.clients[late].paused = false;
    converge(&mut s, 12_000);
    assert_all_same(&s);
}

/// A targeted reliable RPC, to hold a paused client's queue at the watermark.
#[euc_replication::rpc(to_client, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct Poke {
    pub id: u16,
}

#[test]
fn slow_readers_cannot_hold_the_catch_up_cap() {
    // #878 review C2: enough clients to fill MAX_CATCHUP_BYTES_HELD each let one page through
    // about every 4.5 s: fast enough that the stall rule never fires, far under a quarter of
    // the catch-up rate. One honest client joins behind them. While its start waits on the
    // cap, a catch-up past CATCHUP_SLOW_FACTOR times its pages' time is abandoned, so the
    // honest client converges within that bound and not when a slow reader finishes.
    let mut builder = builder();
    builder.register_rpc::<Poke>().unwrap();
    let mut setup = Setup {
        params: VoxelNetParams {
            pixels_per_s: 1 << 20,
            ..VoxelNetParams::default()
        },
        builder,
        ..Setup::default()
    };
    setup.chunks = big_chunks;
    setup.desc = euc_voxel_net::VoxelNetDesc {
        region_chunks: (256 / CHUNK) as u8,
        region_radius_m: 200.0,
    };
    let mut s = Session::with(1, setup);
    s.clients[0].view = Some(view_at(128.0, 128.0));
    s.sync_all(300);
    // Every pixel raised and painted, two blocks a request: a catch-up of many pages.
    for by in 0..8u32 {
        for bx in (0..8u32).step_by(2) {
            let edits: Vec<VoxelEdit> = (bx..bx + 2)
                .flat_map(|bx| {
                    let k = (bx * 7 + by * 3) % 11;
                    [
                        rect(bx * 32, by * 32, 32, 32, EditOp::Raise(1 + k as i16)),
                        rect(
                            bx * 32,
                            by * 32,
                            32,
                            32,
                            EditOp::Paint([k as u8 * 20, 7, 9, 255]),
                        ),
                    ]
                })
                .collect();
            push(&mut s, 0, &edits);
            s.step();
        }
    }
    s.settle();
    let region = s.server.chunks().region([0, 0, 256, 256]).unwrap();
    let one = region.max_encoded_len() as u64;
    let bytes = encode_chunk_edits(&region, &s.server.chunks().region_edits(&region))
        .unwrap()
        .len();
    let pages = bytes.div_ceil(MAX_PAGE_BYTES) as u64;
    // One more than the cap holds, so it is full whichever of them waits.
    let fit = MAX_CATCHUP_BYTES_HELD / one;
    let slow_count = fit as usize + 1;
    let slow: Vec<usize> = (0..slow_count)
        .map(|_| {
            let i = s.join();
            s.clients[i].view = Some(view_at(128.0, 128.0));
            i
        })
        .collect();
    // The slow readers fill the cap.
    for _ in 0..1_200 {
        if s.server.voxel().catchup_bytes_held() == fit * one {
            break;
        }
        s.step();
    }
    assert_eq!(
        s.server.voxel().catchup_bytes_held(),
        fit * one,
        "the cap is full"
    );
    // Each slow reader stays connected, but its queue is held at the watermark with `Poke`s,
    // except for one flush every 4.5 s, which lets one page through.
    let drip = 270u64;
    let mut last: Vec<(u64, Option<u16>)> = vec![(s.tick, None); s.clients.len()];
    let honest = s.join();
    s.clients[honest].view = Some(view_at(128.0, 128.0));
    let joined = s.tick;
    let mut poke = 0u16;
    let mut converged = None;
    for _ in 0..40_000 {
        for &i in &slow {
            let Some(conn) = s.conn(i) else { continue };
            let next = s.server.voxel().catch_up(conn).map(|c| c.3);
            if next != last[i].1 {
                last[i] = (s.tick, next);
            }
            if s.tick - last[i].0 >= drip {
                continue;
            }
            while s.server.core.queued_rpcs(conn) < Some(CATCHUP_QUEUE_WATERMARK) {
                let _ = s.server.core.send_rpc_to(conn, Poke { id: poke });
                poke = poke.wrapping_add(1);
            }
        }
        s.step();
        if agrees(&s, honest) {
            converged = Some(s.tick - joined);
            break;
        }
    }
    assert!(
        slow.iter().all(|&i| s.conn(i).is_some()),
        "every slow reader stayed connected"
    );
    let v = s.server.voxel().stats().clone();
    let hz = u64::from(HZ);
    let rate = u64::from(s.server.voxel().catchup_kbps()) * 1024;
    let page_time = (pages * (MAX_PAGE_BYTES as u64 + 30) * hz).div_ceil(rate);
    let bound = CATCHUP_STALL_SECONDS * hz + CATCHUP_SLOW_FACTOR * page_time;
    let took = converged.unwrap_or_else(|| panic!("the honest client never converged: {v:?}"));
    println!(
        "{slow_count} slow readers of {pages} pages; the honest joiner converged in {took} ticks, \
         bound {bound} plus its own {page_time}; {} slow, {} stalled",
        v.catchups_slow, v.catchups_stalled
    );
    assert!(v.catchups_slow >= 1, "{v:?}");
    assert_eq!(
        v.catchups_stalled, 0,
        "the slow readers dodged the stall rule: {v:?}"
    );
    assert!(
        took <= bound + page_time + 10 * hz,
        "converged in {took} ticks, over {bound} + {page_time}"
    );
    assert!(v.peak_catchup_bytes <= MAX_CATCHUP_BYTES_HELD);
}

// The snapshot, the bounds and memory.

#[test]
fn a_catch_up_is_one_snapshot() {
    // V15: a catch-up is encoded once at `S`, so whenever the joiner is `Synced { q }` its region
    // is the server's region at `q`, even while client 0 edits it throughout the catch-up.
    let mut s = Session::with(1, slow_setup());
    s.sync_all(300);
    scatter(&mut s, 0, [0, 0], 800);
    let late = s.join();
    let encoded = |c: &VoxelChunks| {
        let region = c.region([0, 0, SIDE, SIDE]).unwrap();
        encode_chunk_edits(&region, &c.region_edits(&region)).unwrap()
    };
    let mut snapshots = std::collections::BTreeMap::new();
    let mut compared = 0;
    let conn = s.conn(late);
    let mut held: Option<(u32, Vec<u8>)> = None;
    for t in 0..2_400u32 {
        if t % 8 == 0 {
            s.clients[0]
                .request(&[dot([0, 0], t, 1 + (t % 30) as u16)])
                .ok();
        }
        s.step();
        // The drain closes every batch before the flush, so the server's region after a step is
        // its state at its seq.
        let seq = s.server.voxel().seq(ID, [0, 0]).unwrap();
        snapshots
            .entry(seq)
            .or_insert_with(|| encoded(s.server.chunks()));
        // The catch-up's bytes are the region at its seq, and stay so while edits close.
        let conn = conn.or_else(|| s.conn(late));
        if let Some(c) = conn
            && let (Some((_, _, cs, _, _)), Some(bytes)) = (
                s.server.voxel().catch_up(c),
                s.server.voxel().catch_up_bytes(c),
            )
        {
            assert_eq!(
                Some(bytes),
                snapshots.get(&cs).map(Vec::as_slice),
                "encoded at {cs}"
            );
            if let Some((hs, hb)) = &held {
                assert!(*hs == cs && hb == bytes, "one encoding a catch-up");
            }
            held = Some((cs, bytes.to_vec()));
        }
        if let Ok(VoxelFollowState::Synced { seq: q }) = s.clients[late].state([0, 0]) {
            let want = snapshots.get(&q).expect("a seq the server held");
            assert_eq!(&encoded(s.clients[late].chunks()), want, "at seq {q}");
            compared += 1;
        }
    }
    let c = s.clients[late].follow().stats();
    assert!(
        c.catchups_loaded >= 1 && compared > 0 && held.is_some(),
        "{c:?}"
    );
    let v = s.server.voxel().stats();
    assert_eq!(v.catchups_started, 1, "{v:?}");
    assert!(v.pages_sent > 2, "a catch-up of several pages");
    converge(&mut s, 6_000);
    assert_all_same(&s);
}

#[test]
fn pages_past_the_regions_bound_are_refused() {
    // The test plays the server: pages straight to the client, for region [0, 0] at a seq above
    // what it holds.
    let mut s = edited(1, 1);
    let conn = s.conn(0).unwrap();
    let seq = s.server.voxel().seq(ID, [0, 0]).unwrap() + 100;
    let region = s.server.chunks().region([0, 0, SIDE, SIDE]).unwrap();
    let bound = region.max_encoded_len().div_ceil(MAX_PAGE_BYTES) as u16;
    s.resyncs = false;
    let send = |s: &mut Session, p: VoxelRegionPage| {
        s.server.core.send_rpc_to(conn, p).unwrap();
        s.step();
    };
    let refused = |s: &Session| s.clients[0].follow().stats().pages_refused;
    // Too many pages: refused at page 0.
    send(&mut s, page_of(seq, 0, bound + 1, vec![1; 8]));
    assert_eq!(refused(&s), 1);
    // A page past `pages`, a duplicate, a skipped page and a changed `pages`.
    for (k, bad) in [
        (2, page_of(seq + 1, 5, 3, vec![1])),
        (3, page_of(seq + 2, 0, 3, vec![1])),
        (4, page_of(seq + 3, 0, 3, vec![1])),
        (5, page_of(seq + 4, 0, 3, vec![1])),
    ] {
        let k: u64 = k;
        match k {
            2 => {
                send(&mut s, page_of(seq + 1, 0, 3, vec![1]));
                send(&mut s, bad);
            }
            3 => {
                send(&mut s, bad.clone());
                send(&mut s, page_of(seq + 2, 0, 3, vec![1]));
                // A duplicate page 0 restarts (G2), so send a duplicate page 1.
                send(&mut s, page_of(seq + 2, 1, 3, vec![1]));
                send(&mut s, page_of(seq + 2, 1, 3, vec![1]));
            }
            4 => {
                send(&mut s, bad);
                send(&mut s, page_of(seq + 3, 2, 3, vec![1]));
            }
            _ => {
                send(&mut s, bad);
                send(&mut s, page_of(seq + 4, 1, 4, vec![1]));
            }
        }
        assert_eq!(refused(&s), k, "case {k}");
    }
    // Nothing was loaded: the region holds what the stream gave it.
    assert_ne!(
        s.clients[0].state([0, 0]).unwrap(),
        VoxelFollowState::Synced { seq: seq + 4 }
    );
    // Bytes that do not decode, at the last page.
    send(&mut s, page_of(seq + 5, 0, 1, vec![0xff; 4]));
    assert_eq!(refused(&s), 6);
    // Every refusal re-armed one resync for when its run ended.
    s.resyncs = true;
    s.run(300);
    assert!(s.clients[0].follow().stats().resyncs_sent >= 1);
    converge(&mut s, 3_000);
    assert_all_same(&s);
}

#[test]
fn a_refused_run_resyncs_only_after_it_ends() {
    let mut s = edited(1, 1);
    let conn = s.conn(0).unwrap();
    let seq = s.server.voxel().seq(ID, [0, 0]).unwrap() + 50;
    s.server
        .core
        .send_rpc_to(conn, page_of(seq, 0, 4, vec![1]))
        .unwrap();
    s.server
        .core
        .send_rpc_to(conn, page_of(seq, 2, 4, vec![1]))
        .unwrap();
    s.step();
    s.run(60);
    assert_eq!(
        s.clients[0].follow().stats().resyncs_sent,
        0,
        "not before the run ends"
    );
    s.server
        .core
        .send_rpc_to(conn, page_of(seq, 3, 4, vec![1]))
        .unwrap();
    s.step();
    s.run(60);
    assert_eq!(
        s.clients[0].follow().stats().resyncs_sent,
        1,
        "once at its end"
    );
    converge(&mut s, 3_000);
    assert_all_same(&s);
}

#[test]
fn a_catch_up_restarted_at_the_same_seq_converges() {
    // G2: a client leaves during paging and comes back with no edit in between, so the new
    // catch-up has the same key; page 0 starts it afresh.
    let mut s = Session::with(1, slow_setup());
    s.sync_all(300);
    scatter(&mut s, 0, [0, 0], 1_600);
    let late = s.join();
    s.connect_all();
    let conn = s.conn(late).unwrap();
    let mut left = false;
    for _ in 0..3_000 {
        s.step();
        if !left
            && let Some((_, _, _, next, pages)) = s.server.voxel().catch_up(conn)
            && next > 1
            && next < pages
        {
            faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000_000);
            s.clients[late].view = Some(far());
            s.run(300);
            s.clients[late].view = Some(centre());
            s.run(5);
            faults::clear();
            left = true;
        }
        if left && agrees(&s, late) {
            break;
        }
    }
    assert!(left, "left during paging");
    converge(&mut s, 6_000);
    assert_all_same(&s);
    let c = s.clients[late].follow().stats();
    assert!(c.assembly_restarted + c.assembly_replaced >= 1, "{c:?}");
}

#[test]
fn a_catch_up_converges_under_a_full_edit_stream() {
    let mut s = edited(1, 1);
    let late = s.join();
    // Client 0 edits [0, 0] at its full request rate throughout the joiner's catch-up.
    for t in 0..1_200u32 {
        if t % 8 == 0 {
            s.clients[0]
                .request(&[dot([0, 0], t, 1 + (t % 40) as u16)])
                .ok();
        }
        s.step();
    }
    converge(&mut s, 6_000);
    assert_all_same(&s);
    let c = s.clients[late].follow().stats();
    assert_eq!(c.buffer_overflows, 0, "{c:?}");
}

#[test]
fn the_server_warns_once_when_the_catch_up_buffer_cannot_cover_the_rates() {
    // VOX-14 (#878 review N2): a catch-up of B bytes at c overlaps B × e / c of batches plus one
    // tick group, which MAX_ASSEMBLY_BUFFER_BYTES must hold.
    let big = |params: VoxelNetParams| {
        let mut config = ReplicationConfig::default();
        config.budget_kbps_avg = 256;
        config.budget_kbps_peak = 256;
        let mut setup = Setup {
            params,
            config,
            ..Setup::default()
        };
        setup.chunks = big_chunks;
        setup.desc = euc_voxel_net::VoxelNetDesc {
            region_chunks: (256 / CHUNK) as u8,
            region_radius_m: 200.0,
        };
        Session::with(1, setup)
    };
    // The defaults give none, at the default region and at MAX_REGION_PIXELS.
    let s = Session::with(1, Setup::default());
    assert_eq!(s.server.voxel().stats().catchup_buffer_warnings, 0);
    let s = big(VoxelNetParams::default());
    assert_eq!(s.server.voxel().stats().catchup_buffer_warnings, 0);
    // The settings' widest ratio, 127 to 1, at a budget of 256: one warning.
    let mut s = big(VoxelNetParams {
        edits_kbps: 127,
        catchup_kbps: 1,
        ..VoxelNetParams::default()
    });
    let v = s.server.voxel();
    assert_eq!((v.edits_kbps(), v.catchup_kbps()), (127, 1));
    assert_eq!(v.stats().catchup_buffer_warnings, 1);
    // Once, however often the rates are set again.
    let p = s.server.voxel().params();
    s.server.voxel_mut().set_params(p);
    s.server.voxel_mut().set_budget_kbps_avg(256);
    s.run(10);
    assert_eq!(s.server.voxel().stats().catchup_buffer_warnings, 1);
    // At MAX_REGION_PIXELS with texels a catch-up is about 824 KB of messages (8-pixel chunks): a ratio of 5
    // overlaps about 4.13 MB with the tick group, within the 4 MiB; 6 is past it.
    for (e, warned) in [(5, 0), (6, 1)] {
        let s = big(VoxelNetParams {
            edits_kbps: 16 * e,
            catchup_kbps: 16,
            ..VoxelNetParams::default()
        });
        assert_eq!(
            s.server.voxel().stats().catchup_buffer_warnings,
            warned,
            "ratio {e}"
        );
    }
}

/// One 256 × 256 region ([`euc_voxel_net::MAX_REGION_PIXELS`]) with texels, so the cap binds.
fn big_chunks() -> VoxelChunks {
    let side = 256u32;
    let ground =
        euc_voxel_data::HeightField::from_fn(side, side, |x, y| Some(((x ^ y) % 9) as u16 + 1));
    let rgba: Vec<u8> = (0..side * side)
        .flat_map(|i| [i as u8, (i >> 8) as u8, 7, 255])
        .collect();
    let image = euc_voxel_data::PixelImage::new(side, side, &rgba).unwrap();
    let mut c = VoxelChunks::new(ground, CHUNK)
        .unwrap()
        .with_texels(&image)
        .unwrap();
    c.clear_dirty();
    c
}

#[test]
fn catch_up_memory_is_one_region() {
    // G1: each catch-up charges its region's bound, and the charges over every client stay
    // within MAX_CATCHUP_BYTES_HELD; past it, a client waits for a later flush.
    let mut setup = slow_setup();
    setup.chunks = big_chunks;
    setup.desc = euc_voxel_net::VoxelNetDesc {
        region_chunks: (256 / CHUNK) as u8,
        region_radius_m: 200.0,
    };
    let mut s = Session::with(1, setup);
    // The region's centre: the fixture's centre is outside its radius.
    s.clients[0].view = Some(view_at(128.0, 128.0));
    s.sync_all(300);
    scatter(&mut s, 0, [0, 0], 1_600);
    let region = s.server.chunks().region([0, 0, 256, 256]).unwrap();
    let one = region.max_encoded_len() as u64;
    let joiners = (MAX_CATCHUP_BYTES_HELD / one) as usize + 4;
    for _ in 0..joiners {
        let i = s.join();
        s.clients[i].view = Some(view_at(128.0, 128.0));
    }
    let mut peak = 0;
    let mut waited = false;
    for _ in 0..12_000 {
        s.step();
        let v = s.server.voxel();
        let held = v.catchup_bytes_held();
        peak = peak.max(held);
        let active = (1..s.clients.len())
            .filter(|&i| s.conn(i).is_some_and(|c| v.catch_up(c).is_some()))
            .count() as u64;
        assert_eq!(held, active * one, "each live catch-up charges one bound");
        waited |= held + one > MAX_CATCHUP_BYTES_HELD;
        if (0..s.clients.len()).all(|i| agrees(&s, i)) {
            break;
        }
    }
    assert!(peak <= MAX_CATCHUP_BYTES_HELD, "{peak}");
    assert!(
        waited,
        "the cap bound: {joiners} joiners at {one} bytes, peak {peak}"
    );
    assert_eq!(s.server.voxel().stats().peak_catchup_bytes, peak);
    converge(&mut s, 12_000);
    assert_all_same(&s);
}
