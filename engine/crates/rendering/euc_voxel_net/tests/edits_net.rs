//! VOX-08d's gate: replicated voxel edits. A server and clients on one loopback network drive
//! the replication cores directly, in spatial relevancy, as NARR-07's tests do; the fixture field
//! is generated in the test.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use common::*;
use euc_ecs::World;
use euc_replication::{
    faults::{self, FaultKind, SendFault},
    keyframe_hook_id, NetOrigin, NetReplicate, ReplayDesc, ReplayReader, ReplaySource,
    ReplicationChannels, ReplicationClient, ReplicationConfig, ReplicationRegistry, RpcInbox,
    RpcRejectReason, MAX_RPC_BYTES,
};
use euc_transport::{BitWriter, ConnectionId, NetCodec};
use euc_voxel_data::{
    encode_edits, EditOp, EditShape, VoxelChunks, VoxelEdit, CHUNK_EDITS_VERSION, EDITS_VERSION,
};
use euc_voxel_net::reasons::{
    BUDGET, BUSY, EDIT_COUNT, NOT_RELEVANT, NO_TEXELS, OUTSIDE, TOO_LARGE, UNKNOWN_FIELD,
    UNKNOWN_REGION,
};
use euc_voxel_net::{
    add_voxel_keyframe_sink, add_voxel_keyframe_source, edit_len, field_fold, install_voxel_follow,
    register_voxel_replication, FieldGeometry, NetEdits, NetVoxelField, NetVoxelRegion,
    VoxelEditRequest, VoxelFollowState, VoxelNetDesc, VoxelNetError, VoxelNetField, VoxelNetFields,
    VoxelNetParams, VoxelNetServer, VoxelResync, EDITS_HEADER_BYTES, MAX_EDITS_PER_REQUEST,
    MAX_EDIT_BYTES, MAX_EDIT_REGIONS, MAX_ONE_EDIT_BYTES, MAX_PENDING_EDIT_BYTES,
    MAX_PENDING_EDIT_BYTES_PER_CONNECTION, MAX_REGION_PIXELS, VOXEL_KEYFRAME_SOURCE,
};

// Helpers.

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

/// FNV-1a 64, an independent implementation for pins.
fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A connected session whose clients follow every region.
fn synced(clients: usize) -> Session {
    let mut s = Session::new(clients);
    s.sync_all(300);
    s
}

fn synced_with(clients: usize, setup: Setup) -> Session {
    let mut s = Session::with(clients, setup);
    s.sync_all(300);
    s
}

fn request_id(s: &Session) -> u16 {
    s.server.registry.rpc_id::<VoxelEditRequest>().unwrap()
}

/// A hand-made `VoxelEditRequest` frame, encoded as a client that skips its own checks would.
fn request_frame(s: &Session, field: u8, edits: &[VoxelEdit]) -> Vec<u8> {
    let rpc = VoxelEditRequest {
        field,
        edits: NetEdits(edits.to_vec()),
    };
    rpc_message(s.tick + 1, request_id(s), |w| rpc.encode(w).unwrap())
}

/// Client `i` sends `edits` to field `field` unchecked.
fn raw_request(s: &mut Session, i: usize, field: u8, edits: &[VoxelEdit]) {
    let bytes = request_frame(s, field, edits);
    raw_send(s, i, &bytes);
}

/// The validator refusals of the last receive: (from, reason, disconnected).
fn refusals(s: &Session) -> Vec<(ConnectionId, RpcRejectReason, bool)> {
    s.server
        .rejections()
        .iter()
        .map(|r| (r.from, r.reason, r.disconnected))
        .collect()
}

fn rect(x: u32, y: u32, w: u32, h: u32, op: EditOp) -> VoxelEdit {
    VoxelEdit {
        shape: EditShape::Rect { rect: [x, y, w, h] },
        op,
    }
}

fn disc(cx: u32, cy: u32, radius: u32, op: EditOp) -> VoxelEdit {
    VoxelEdit {
        shape: EditShape::Disc {
            centre: [cx, cy],
            radius,
        },
        op,
    }
}

/// Every chunk's bytes and edits, and every texel, of `a` and `b` agree.
fn assert_same(a: &VoxelChunks, b: &VoxelChunks, what: &str) {
    for c in a.chunks() {
        assert_eq!(
            a.chunk_bytes(c),
            b.chunk_bytes(c),
            "{what}: chunk {c:?}'s bytes"
        );
        assert_eq!(
            a.chunk_edits(c),
            b.chunk_edits(c),
            "{what}: chunk {c:?}'s edits"
        );
    }
    assert!(same_field(a, b), "{what}: heights or texels");
}

/// FNV of every chunk's bytes, row-major.
fn field_hash(c: &VoxelChunks) -> u64 {
    fnv(c.chunks().flat_map(|k| c.chunk_bytes(k)))
}

/// A seeded edit of at most `side` pixels a side, somewhere in the field.
fn seeded_edit(rng: &mut Rng, side: u32) -> VoxelEdit {
    let op = match rng.below(4) {
        0 => EditOp::Set(Some(rng.below(40) as u16)),
        1 => EditOp::Raise(rng.below(9) as i16 - 4),
        2 => EditOp::Paint([rng.below(256) as u8, 40, 90, 255]),
        _ => EditOp::Blend([200, rng.below(256) as u8, 10, 128]),
    };
    let (x, y) = (
        rng.below(u64::from(FIELD[0])),
        rng.below(u64::from(FIELD[1])),
    );
    match rng.below(3) {
        0 => VoxelEdit {
            shape: EditShape::Pixel { x, y },
            op,
        },
        1 => rect(
            x,
            y,
            1 + rng.below(u64::from(side)),
            1 + rng.below(u64::from(side)),
            op,
        ),
        _ => disc(x, y, rng.below(u64::from(side / 2)), op),
    }
}

/// The voxel bytes of edit-batch multicasts the server queued since it started.
fn batch_bytes(s: &Session) -> u64 {
    s.server.voxel().stats().batch_bytes
}

// The stream converges.

#[test]
fn two_clients_converge_on_the_servers_field() {
    let mut s = synced(2);
    let base = chunks();
    let mut rng = Rng(0x5eed_08d0);
    let (mut sent, mut skipped) = (0u32, 0u32);
    // 300 requests, both clients each sending one every eighth tick (7.5 a second, under the
    // RPC's 8), across overlapping regions, heights and texels.
    for t in 0..1_200u32 {
        let i = match t % 8 {
            0 => Some(0),
            4 => Some(1),
            _ => None,
        };
        if let Some(i) = i {
            let n = 1 + rng.below(2) as usize;
            let edits: Vec<VoxelEdit> = (0..n).map(|_| seeded_edit(&mut rng, 6)).collect();
            match s.clients[i].request(&edits) {
                Ok(()) => sent += 1,
                Err(VoxelNetError::Budget) => skipped += 1,
                Err(e) => panic!("tick {t}: {e}"),
            }
        }
        s.step();
    }
    s.settle();
    assert!(
        sent >= 250,
        "{sent} requests sent, {skipped} held by the client's bucket"
    );
    let server = s.server.chunks();
    assert!(!same_field(server, &base), "the edits changed the field");
    for i in 0..2 {
        assert_same(server, s.clients[i].chunks(), &format!("client {i}"));
        assert!(s.clients[i].all_synced());
        let f = s.clients[i].follow().stats();
        assert_eq!((f.gaps, f.dropped, f.mismatched), (0, 0, 0), "client {i}");
    }
    let v = s.server.voxel().stats();
    assert_eq!(v.accepted, u64::from(sent));
    assert_eq!(
        v.rejected_total(BUDGET) + v.rejected_total(BUSY),
        0,
        "no budget or busy"
    );
    assert_eq!(v.batches_dropped, 0, "no dropped multicast");
    assert_eq!(
        s.server.core.rpc_stats().rejected(),
        0,
        "no Invalid or RateLimited"
    );
    assert_eq!(
        field_hash(server),
        0xe2f7_d86a_4471_7738,
        "the server's field after the seeded edits"
    );
}

// Stage 1: the validator.

#[test]
fn rejected_edits_change_nothing() {
    let recorder = Recorder {
        refuse_x: Some(3),
        ..Recorder::default()
    };
    let seen = Arc::clone(&recorder.seen);
    let setup = Setup {
        builder: builder_with(&desc(), recorder),
        ..Setup::default()
    };
    let mut s = synced_with(2, setup);
    s.clients[1].view = Some(far());
    s.run(60);
    let base = chunks();
    let raise = EditOp::Raise(1);
    let px = |x, y| VoxelEdit {
        shape: EditShape::Pixel { x, y },
        op: raise,
    };
    let max = u32::MAX;
    let cases: Vec<(usize, u8, Vec<VoxelEdit>, &str)> = vec![
        (0, 9, vec![px(1, 1)], UNKNOWN_FIELD),
        (0, 9, vec![], UNKNOWN_FIELD),
        (0, ID, vec![], EDIT_COUNT),
        (0, ID, vec![px(1, 1); 17], EDIT_COUNT),
        (0, ID, vec![px(max, 0); 17], EDIT_COUNT),
        (0, ID, vec![px(max, 1)], OUTSIDE),
        (
            0,
            ID,
            vec![px(1, 1), rect(max, max, max, max, raise)],
            OUTSIDE,
        ),
        (0, ID, vec![disc(max, max, 1, raise)], OUTSIDE),
        (0, ID, vec![disc(max, max, max, raise)], TOO_LARGE),
        (0, ID, vec![rect(0, 0, max, max, raise)], TOO_LARGE),
        (0, ID, vec![disc(0, 0, max, raise)], TOO_LARGE),
        (0, ID, vec![rect(0, 0, 33, 1, raise)], TOO_LARGE),
        (0, ID, vec![rect(0, 0, 1, 33, raise)], TOO_LARGE),
        (0, ID, vec![rect(0, 0, 32, 32, raise); 5], TOO_LARGE),
        (1, ID, vec![px(5, 5)], NOT_RELEVANT),
        (0, ID, vec![px(5, 5), px(3, 9)], POLICY_REASON),
        (
            0,
            ID,
            vec![rect(80, 50, 100, 100, raise), px(3, 0)],
            POLICY_REASON,
        ),
    ];
    for (k, (i, field, edits, reason)) in cases.into_iter().enumerate() {
        seen.lock().unwrap().clear();
        let before = s.server.voxel().stats().batches_sent;
        raw_request(&mut s, i, field, &edits);
        s.step();
        let conn = s.conn(i).unwrap();
        assert_eq!(
            refusals(&s),
            [(conn, RpcRejectReason::Invalid(reason), false)],
            "case {k}"
        );
        s.run(10);
        assert!(s.conn(i).is_some(), "case {k}: the connection stays up");
        assert_eq!(
            s.server.voxel().stats().batches_sent,
            before,
            "case {k}: no batch"
        );
        assert!(
            same_field(s.server.chunks(), &base),
            "case {k}: the field is unchanged"
        );
        if reason == POLICY_REASON {
            let seen = seen.lock().unwrap().clone();
            assert!(
                seen.contains(&[3, 9, 4, 10]) || seen.contains(&[3, 0, 4, 1]),
                "case {k}"
            );
            if k == 16 {
                assert_eq!(seen[0], [80, 50, 96, 64], "the policy gets the clipped box");
            }
        }
    }
    assert_eq!(s.server.voxel().stats().accepted, 0);
    // Texel ops on a field without texels.
    let setup = Setup {
        chunks: || chunks_with(1, CHUNK, false),
        ..Setup::default()
    };
    let mut s = Session::with(1, setup);
    s.clients.clear();
    s.join_with(&builder(), desc(), chunks_with(1, CHUNK, false), None);
    s.sync_all(300);
    raw_request(&mut s, 0, ID, &[VoxelEdit::paint(1, 1, [1, 2, 3, 4])]);
    s.step();
    let conn = s.conn(0).unwrap();
    assert_eq!(
        refusals(&s),
        [(conn, RpcRejectReason::Invalid(NO_TEXELS), false)]
    );
    assert!(same_field(s.server.chunks(), &chunks_with(1, CHUNK, false)));
}

/// The bytes of a `VoxelEditRequest` for field `ID` whose list is `mved`, raw.
fn mved_frame(s: &Session, mved: &[u8], len: Option<u64>) -> Vec<u8> {
    rpc_message(s.tick + 1, request_id(s), |w: &mut BitWriter<'_>| {
        w.write_bits(u64::from(ID), 8).unwrap();
        w.write_bits(len.unwrap_or(mved.len() as u64), 10).unwrap();
        for &b in mved {
            w.write_bits(u64::from(b), 8).unwrap();
        }
    })
}

/// Sends `bytes` from client 1 of a fresh two-client session: what was recorded and whether
/// client 1 is still connected, while client 0 still edits.
fn attack(bytes: impl FnOnce(&Session) -> Vec<u8>) -> (Vec<(RpcRejectReason, bool)>, bool) {
    let mut s = synced(2);
    let frame = bytes(&s);
    raw_send(&mut s, 1, &frame);
    s.step();
    let rejected = refusals(&s).into_iter().map(|(_, r, d)| (r, d)).collect();
    s.run(10);
    s.clients[0].request(&[set(2, 2, 30)]).unwrap();
    s.settle();
    assert_eq!(
        s.server.voxel().stats().accepted,
        1,
        "the honest client still edits"
    );
    assert_same(s.server.chunks(), s.clients[0].chunks(), "client 0");
    (rejected, s.conn(1).is_some())
}

#[test]
fn malformed_edit_bytes_disconnect() {
    let good = encode_edits(&[set(1, 1, 3)]);
    let mut trailing = good.clone();
    trailing.push(0);
    let mut miscounted = good.clone();
    miscounted[6] = 2;
    let cases: Vec<(&str, Vec<u8>, Option<u64>)> = vec![
        ("no magic", b"MVEX\x01\x00\x00\x00\x00\x00".to_vec(), None),
        ("trailing bytes", trailing, None),
        ("a count the bytes cannot hold", miscounted, None),
        (
            "an unknown tag",
            [&good[..10], &[9u8; 13][..]].concat(),
            None,
        ),
        ("a length past the cap", vec![0; 0], Some(1_000)),
    ];
    for (what, mved, len) in cases {
        let (rejected, connected) = attack(|s| mved_frame(s, &mved, len));
        assert_eq!(rejected, [(RpcRejectReason::Malformed, true)], "{what}");
        assert!(!connected, "{what}: disconnected");
    }
}

#[test]
fn an_unknown_mved_version_is_malformed() {
    let mut mved = encode_edits(&[VoxelEdit::paint(1, 1, [9, 9, 9, 9])]);
    assert_eq!(u16::from_le_bytes([mved[4], mved[5]]), EDITS_VERSION);
    mved[4..6].copy_from_slice(&3u16.to_le_bytes());
    let (rejected, connected) = attack(|s| mved_frame(s, &mved, None));
    assert_eq!(rejected, [(RpcRejectReason::Malformed, true)]);
    assert!(!connected);
}

#[test]
fn a_flood_of_requests_is_rate_limited() {
    let mut s = synced(1);
    let mut accepted = Vec::new();
    let mut limited = 0u64;
    for t in 0..180u32 {
        for k in 0..100u32 {
            let frame = request_frame(&s, ID, &[set(k % 96, t % 64, 2)]);
            let conn = s.clients[0].endpoint.connections_mut().next().unwrap();
            if conn.send(s.channels.events, &frame).is_err() {
                break;
            }
        }
        s.step();
        accepted.push(s.server.voxel().stats().accepted);
        limited += refusals(&s)
            .iter()
            .filter(|r| r.1 == RpcRejectReason::RateLimited && !r.2)
            .count() as u64;
    }
    assert!(s.conn(0).is_some(), "a flood never disconnects");
    // The server's burst: `SERVER_BURST_SECONDS` of the limit of 8 (24 since REPL-42).
    let burst = 8 * u64::from(euc_replication::SERVER_BURST_SECONDS);
    let first = accepted[59];
    assert!(
        (burst..=burst + 8).contains(&first),
        "the burst of {burst} at once, then 8 a second: {first} in the first second"
    );
    assert_eq!(
        accepted[0].min(burst),
        accepted[0],
        "at most the burst at once"
    );
    for (sec, n) in [(1, 119), (2, 179)] {
        assert!(
            accepted[n] <= burst + 8 * (sec + 1),
            "{} by second {}",
            accepted[n],
            sec + 1
        );
    }
    let stats = s.server.core.rpc_stats();
    assert_eq!(
        stats.rate_limited + stats.accepted,
        stats.rate_limited + accepted[179]
    );
    assert!(stats.rate_limited > 1_000 && limited > 0);
}

/// Four 32 × 32 raises, one in each of four regions: 4,096 pixels and four slices.
fn four_squares(by: i16) -> Vec<VoxelEdit> {
    [(0, 0), (32, 0), (64, 0), (0, 32)]
        .into_iter()
        .map(|(x, y)| rect(x, y, 32, 32, EditOp::Raise(by)))
        .collect()
}

#[test]
fn the_pixel_budget_refuses_past_its_rate() {
    let mut s = synced(1);
    let conn = s.conn(0).unwrap();
    // The burst is 2 × 8,192 = 16,384: by area alone four requests of 4,096 fit; with the
    // slices (4 × 256 each) the fourth does not.
    for by in 1..=4 {
        raw_request(&mut s, 0, ID, &four_squares(by));
    }
    s.step();
    let v = s.server.voxel().stats();
    assert_eq!(v.accepted, 3);
    assert_eq!(v.rejected_for(conn, BUDGET), 1);
    assert!(
        refusals(&s).is_empty(),
        "the drain's refusals are not replication's"
    );
    let mut oracle = chunks();
    for by in 1..=3 {
        for e in four_squares(by) {
            oracle.apply(&e);
        }
    }
    assert!(
        same_field(s.server.chunks(), &oracle),
        "only the accepted requests"
    );
    // A second later 8,192 has come back: one more passes, then the next is refused.
    s.run(60);
    raw_request(&mut s, 0, ID, &four_squares(5));
    raw_request(&mut s, 0, ID, &four_squares(6));
    s.step();
    let v = s.server.voxel().stats();
    assert_eq!((v.accepted, v.rejected_for(conn, BUDGET)), (4, 2));

    // A request refused as busy charges nothing (R3).
    let mut s = synced(1);
    let conn = s.conn(0).unwrap();
    s.server.voxel_mut().force_seq(ID, [0, 0], u32::MAX);
    raw_request(&mut s, 0, ID, &four_squares(1));
    let others: Vec<VoxelEdit> = [(32, 0), (64, 0), (32, 32), (64, 32)]
        .into_iter()
        .map(|(x, y)| rect(x, y, 32, 32, EditOp::Raise(1)))
        .collect();
    for _ in 0..3 {
        raw_request(&mut s, 0, ID, &others);
    }
    s.step();
    let v = s.server.voxel().stats();
    assert_eq!(v.rejected_for(conn, BUSY), 1);
    assert_eq!(
        (v.accepted, v.rejected_for(conn, BUDGET)),
        (3, 0),
        "busy charged nothing"
    );

    // The client's own checks: past the whole bucket is `TooLarge`, short now is `Budget`.
    let setup = Setup {
        params: VoxelNetParams {
            pixels_per_s: 4_096,
            ..VoxelNetParams::default()
        },
        ..Setup::default()
    };
    let mut s = synced_with(1, setup);
    assert!(matches!(
        s.clients[0].request(&four_squares(1)),
        Err(VoxelNetError::TooLarge)
    ));
    // Two squares cost 2,560 of the client's 4,096: the next two are short now.
    let two = &four_squares(1)[..2];
    s.clients[0].request(two).unwrap();
    assert!(matches!(
        s.clients[0].request(two),
        Err(VoxelNetError::Budget)
    ));
    s.run(60);
    s.clients[0].request(two).unwrap();
    s.settle();
    assert_eq!(s.server.voxel().stats().accepted, 2);
    assert_eq!(s.server.voxel().stats().rejected.len(), 0);
}

#[test]
fn oversize_requests_are_refused() {
    let mut s = synced(1);
    let largest = rect(1, 1, 1, 1, EditOp::Paint([1, 2, 3, 4]));
    assert_eq!(edit_len(&largest), MAX_ONE_EDIT_BYTES);
    // A list over `MAX_EDIT_BYTES` (44 of the largest edit) is refused before anything goes,
    // by the count the cap is derived from, and the codec refuses its bytes too.
    let over = vec![largest; MAX_EDITS_PER_REQUEST as usize + 1];
    assert!(encode_edits(&over).len() > MAX_EDIT_BYTES);
    assert!(matches!(
        s.clients[0].request(&over),
        Err(VoxelNetError::Refused(EDIT_COUNT))
    ));
    let mut buf = vec![0u8; 2_048];
    let mut w = BitWriter::new(&mut buf);
    assert!(
        NetEdits(over).encode(&mut w).is_err(),
        "the codec refuses the list"
    );
    // A box past the area or a region's side.
    assert!(matches!(
        s.clients[0].request(&[rect(0, 0, 33, 31, EditOp::Raise(1))]),
        Err(VoxelNetError::Refused(TOO_LARGE))
    ));
    assert!(matches!(
        s.clients[0].request(&[rect(0, 0, 32, 32, EditOp::Raise(1)); 5]),
        Err(VoxelNetError::Refused(TOO_LARGE))
    ));
    s.run(5);
    assert_eq!(s.server.core.rpc_stats().accepted, 0, "nothing was sent");
    // A hand-built frame over `MAX_RPC_BYTES`.
    let mut frame = request_frame(&s, ID, &[set(1, 1, 1)]);
    frame.resize(MAX_RPC_BYTES + 64, 0);
    raw_send(&mut s, 0, &frame);
    s.step();
    let r = refusals(&s);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].1, RpcRejectReason::Oversize);
    assert!(same_field(s.server.chunks(), &chunks()));
}

#[test]
fn an_edit_touches_at_most_four_regions() {
    // Every box no wider or taller than a region, anywhere, touches at most four regions.
    let geom = *fixture_fields().geometry(ID).unwrap();
    for w in [1, 2, 31, 32] {
        for h in [1, 17, 32] {
            for y in 0..FIELD[1] {
                for x in 0..FIELD[0] {
                    let clipped = [x, y, (x + w).min(FIELD[0]), (y + h).min(FIELD[1])];
                    assert!(geom.regions_of(clipped).count() <= MAX_EDIT_REGIONS);
                }
            }
        }
    }
    let mut s = synced(1);
    raw_request(&mut s, 0, ID, &[rect(0, 0, 33, 4, EditOp::Raise(1))]);
    s.step();
    assert_eq!(refusals(&s)[0].1, RpcRejectReason::Invalid(TOO_LARGE));
    let mut rng = Rng(42);
    let regions = s.clients[0].regions();
    let seqs = |s: &Session| -> Vec<u32> {
        regions
            .iter()
            .map(|&r| s.server.voxel().seq(ID, r).unwrap())
            .collect()
    };
    for _ in 0..40 {
        let e = rect(
            rng.below(96),
            rng.below(64),
            1 + rng.below(32),
            1 + rng.below(32),
            EditOp::Raise(1),
        );
        let before = seqs(&s);
        raw_request(&mut s, 0, ID, &[e]);
        s.run(9);
        let after = seqs(&s);
        let touched = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert!(
            (1..=MAX_EDIT_REGIONS).contains(&touched),
            "{e:?}: {touched} batches"
        );
    }
    s.settle();
    assert_same(s.server.chunks(), s.clients[0].chunks(), "client 0");
}

// Stage 3: pacing and the queue.

#[test]
fn one_clients_edits_cost_each_peer_a_bounded_byte_rate() {
    let kbps = 4u32;
    let setup = Setup {
        params: VoxelNetParams {
            pixels_per_s: 1 << 20,
            edits_kbps: kbps,
            ..VoxelNetParams::default()
        },
        ..Setup::default()
    };
    let mut s = synced_with(3, setup);
    // The session's moving pawn gives the peers' snapshot staleness.
    s.run(60);
    // Sixteen edits crossing four regions each, every request: as many slices as V8 allows.
    let corner = |k: u32| {
        let (cx, cy) = if k.is_multiple_of(2) {
            (32, 32)
        } else {
            (64, 32)
        };
        rect(cx - 1 - k % 3, cy - 1, 2 + k % 3, 2, EditOp::Raise(1))
    };
    let start_bytes = batch_bytes(&s);
    let start_accepted = s.server.voxel().stats().accepted;
    let mut worst_lag = 0u64;
    for t in 0..600u64 {
        if t % 8 == 0 {
            let edits: Vec<VoxelEdit> = (0..16).map(|k| corner(k + t as u32)).collect();
            raw_request(&mut s, 0, ID, &edits);
        }
        s.step();
        for i in 1..3 {
            let lag = s.clients[i]
                .world
                .query::<&Mover>()
                .iter(&s.clients[i].world)
                .map(|m| s.tick.saturating_sub(u64::from(m.x)))
                .next()
                .unwrap_or(u64::MAX);
            worst_lag = worst_lag.max(lag);
        }
    }
    let bytes = batch_bytes(&s) - start_bytes;
    // Each peer's voxel bytes: at most the rate over 10 s, plus one tick group.
    let bound =
        u64::from(kbps) * 1024 * 10 + 16 * euc_voxel_net::batch_message_bytes(MAX_EDIT_BYTES);
    let v = s.server.voxel().stats();
    let busy = v.rejected_total(BUSY);
    assert!(bytes <= bound, "{bytes} > {bound}");
    assert!(
        bytes > u64::from(kbps) * 1024 * 8,
        "the pacing was the bound"
    );
    assert!(
        v.rejected_for(s.conn(0).unwrap(), BUSY) > 0,
        "the sender filled its share"
    );
    assert!(
        worst_lag <= 12,
        "snapshot staleness on the peers: {worst_lag} ticks"
    );
    s.settle();
    // Every accepted request has gone: the bytes a slice (one edit in one region's batch).
    let v = s.server.voxel().stats();
    let slices = (v.accepted - start_accepted) * 16 * 4;
    let per_slice = (batch_bytes(&s) - start_bytes) as f64 / slices as f64;
    println!(
        "R6: {bytes} voxel bytes to each peer over 10 s at {kbps} KB/s ({:.2} KB/s); \
         {per_slice:.1} bytes a slice for 20-byte edits crossing four regions; {busy} busy",
        bytes as f64 / 10.0 / 1024.0,
    );
    assert!(per_slice <= 20.0 + 36.0, "{per_slice}");
    for i in 0..3 {
        assert_same(
            s.server.chunks(),
            s.clients[i].chunks(),
            &format!("client {i}"),
        );
    }
}

#[test]
fn a_backlog_past_its_cap_refuses_as_busy() {
    let setup = Setup {
        params: VoxelNetParams {
            pixels_per_s: 1 << 20,
            edits_kbps: 1,
            ..VoxelNetParams::default()
        },
        ..Setup::default()
    };
    let mut s = synced_with(6, setup);
    let mut oracle = chunks();
    let conns: Vec<ConnectionId> = (0..6).map(|i| s.conn(i).unwrap()).collect();
    // Sixteen 22-byte edits in one region: 36 + 352 bytes of backlog a request.
    let heavy = |i: usize, k: u32| -> Vec<VoxelEdit> {
        (0..16)
            .map(|j| {
                rect(
                    i as u32 * 5 + j % 4,
                    (k * 4 + j / 4) % 64,
                    1,
                    1,
                    EditOp::Paint([i as u8, k as u8, j as u8, 255]),
                )
            })
            .collect()
    };
    // Per connection: client 0 sends until busy, while client 5's small edits still go.
    let mut k = 0;
    let busy = |s: &Session, c| s.server.voxel().stats().rejected_for(c, BUSY);
    while busy(&s, conns[0]) == 0 {
        let accepted = s.server.voxel().stats().accepted;
        let edits = heavy(0, k);
        raw_request(&mut s, 0, ID, &edits);
        s.run(8);
        if s.server.voxel().stats().accepted > accepted {
            for e in &edits {
                oracle.apply(e);
            }
        }
        k += 1;
        assert!(k < 200, "never busy");
    }
    assert!(s.server.voxel().connection_backlog(conns[0]) <= MAX_PENDING_EDIT_BYTES_PER_CONNECTION);
    let accepted = s.server.voxel().stats().accepted;
    let small = [set(90, 60, 7)];
    raw_request(&mut s, 5, ID, &small);
    s.run(8);
    assert_eq!(
        s.server.voxel().stats().accepted,
        accepted + 1,
        "another sender still goes"
    );
    oracle.apply(&small[0]);
    assert!(refusals(&s).is_empty(), "busy is outside RpcRejections");
    // The field: four more senders fill their shares, then a fifth with none held is busy.
    for (i, &conn) in conns.iter().enumerate().take(5).skip(1) {
        let mut k = 0;
        while busy(&s, conn) == 0 {
            let accepted = s.server.voxel().stats().accepted;
            let edits = heavy(i, k);
            raw_request(&mut s, i, ID, &edits);
            s.step();
            if s.server.voxel().stats().accepted > accepted {
                for e in &edits {
                    oracle.apply(e);
                }
            }
            k += 1;
            if s.server.voxel().backlog(ID).unwrap() + 400 > MAX_PENDING_EDIT_BYTES {
                break;
            }
        }
    }
    assert!(s.server.voxel().backlog(ID).unwrap() <= MAX_PENDING_EDIT_BYTES);
    let held = s.server.voxel().connection_backlog(conns[5]);
    assert!(held < MAX_PENDING_EDIT_BYTES_PER_CONNECTION);
    let before = busy(&s, conns[5]);
    raw_request(&mut s, 5, ID, &heavy(5, 0));
    s.step();
    assert_eq!(busy(&s, conns[5]), before + 1, "past the field's cap");
    assert!(
        same_field(s.server.chunks(), &oracle),
        "busy requests changed nothing"
    );
    // A seq at `u32::MAX` refuses as busy and never wraps.
    s.server.voxel_mut().force_seq(ID, [2, 1], u32::MAX - 1);
    let before = s.server.voxel().stats().accepted;
    let one = [set(95, 63, 1)];
    raw_request(&mut s, 5, ID, &one);
    s.run(8);
    assert_eq!(s.server.voxel().stats().accepted, before + 1);
    assert_eq!(s.server.voxel().seq(ID, [2, 1]), Some(u32::MAX));
    let busy_before = busy(&s, conns[5]);
    raw_request(&mut s, 5, ID, &one);
    s.run(8);
    assert_eq!(busy(&s, conns[5]), busy_before + 1);
    assert_eq!(
        s.server.voxel().seq(ID, [2, 1]),
        Some(u32::MAX),
        "never wraps"
    );
}

/// A game's multicast, to fill the queue the voxel batches share.
#[euc_replication::rpc(multicast, reliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Wave {
    pub id: u16,
}

#[test]
fn batches_past_the_multicast_cap_keep_their_order() {
    // Regions one chunk a side: 12 × 8 regions, all in view at the centre.
    let desc = VoxelNetDesc {
        region_chunks: 1,
        region_radius_m: 60.0,
    };
    let mut builder = builder_with(&desc, Recorder::default());
    builder.register_rpc::<Wave>().unwrap();
    let mut config = ReplicationConfig::default();
    config.budget_kbps_avg = 1024;
    config.budget_kbps_peak = 1024;
    let setup = Setup {
        desc,
        params: VoxelNetParams {
            pixels_per_s: 1 << 20,
            edits_kbps: 256,
            ..VoxelNetParams::default()
        },
        config,
        builder,
        ..Setup::default()
    };
    let mut s = synced_with(2, setup);
    let about = s
        .server
        .core
        .net_entity(s.server.voxel().region_entity(ID, [0, 0]).unwrap())
        .unwrap();
    // 40 regions edited in one tick, twice, with 50 game multicasts queued before each flush.
    for round in 0..2u16 {
        for r in 0..8u32 {
            let edits: Vec<VoxelEdit> = (0..5)
                .map(|j| {
                    set(
                        (r * 5 + j) % 12 * 8 + 1,
                        (r * 5 + j) / 12 * 8 + 1,
                        10 + round,
                    )
                })
                .collect();
            raw_request(&mut s, 0, ID, &edits);
        }
        for id in 0..50 {
            s.server.core.multicast(about, Wave { id }).unwrap();
        }
        s.step();
    }
    let waited = s.server.voxel().stats().groups_waited;
    s.settle();
    let v = s.server.voxel().stats();
    assert!(waited > 0, "the full queue made batches wait");
    assert_eq!((v.accepted, v.batches_sent, v.batches_dropped), (16, 80, 0));
    for i in 0..2 {
        let c = &s.clients[i];
        assert_eq!(
            (c.follow().stats().gaps, c.follow().stats().dropped),
            (0, 0),
            "client {i}"
        );
        for k in 0..40u32 {
            let r = [(k % 12) as u16, (k / 12) as u16];
            assert_eq!(
                c.state(r).unwrap(),
                VoxelFollowState::Synced { seq: 2 },
                "{r:?}"
            );
        }
        assert_same(s.server.chunks(), c.chunks(), &format!("client {i}"));
    }
}

// Sync and follow.

#[test]
fn sync_waits_for_multicast_reach() {
    let mut s = Session::new(1);
    s.clients[0].view = Some(far());
    s.connect_all();
    s.run(30);
    let conn = s.conn(0).unwrap();
    let region = s.server.voxel().region_entity(ID, [0, 0]).unwrap();
    let net = s.server.core.net_entity(region).unwrap();
    assert!(!s.server.voxel().is_synced(conn, ID, [0, 0]));
    // The spawns are held back: relevant, not reached, not synced.
    faults::inject(conn, FaultKind::Spawn, SendFault::Blocked, 1_000_000);
    faults::inject(conn, FaultKind::SpawnBatch, SendFault::Blocked, 1_000_000);
    s.clients[0].view = Some(centre());
    let mut held = 0;
    for _ in 0..30 {
        s.step();
        let relevant = s.server.core.is_relevant(conn, net);
        let reached = s.server.core.multicast_reaches(conn, net);
        assert_eq!(s.server.voxel().is_synced(conn, ID, [0, 0]), reached);
        held += usize::from(relevant && !reached);
    }
    assert!(held > 0, "a relevant region not yet reached");
    raw_request(&mut s, 0, ID, &[set(3, 3, 3)]);
    s.step();
    assert_eq!(
        refusals(&s),
        [(conn, RpcRejectReason::Invalid(NOT_RELEVANT), false)]
    );
    assert_eq!(
        s.clients[0].state([0, 0]).unwrap(),
        VoxelFollowState::Unsynced
    );
    faults::clear();
    s.sync_all(300);
    assert!(s.server.voxel().is_synced(conn, ID, [0, 0]));
    s.clients[0].request(&[set(3, 3, 3)]).unwrap();
    s.settle();
    assert_same(s.server.chunks(), s.clients[0].chunks(), "client 0");
    // Out of view again: unsynced on both ends.
    s.clients[0].view = Some(far());
    s.run(200);
    assert!(!s.server.voxel().is_synced(conn, ID, [0, 0]));
    assert_eq!(
        s.clients[0].state([0, 0]).unwrap(),
        VoxelFollowState::Unsynced
    );
}

#[test]
fn an_edited_region_is_followed_after_its_catch_up() {
    // VOX-08e: a joiner gets an edited region by its catch-up, then follows its batches.
    let mut s = synced(1);
    s.clients[0].request(&[set(3, 3, 33)]).unwrap();
    s.settle();
    let late = s.join();
    s.sync_all(600);
    let c = &s.clients[late];
    assert_eq!(
        c.state([0, 0]).unwrap(),
        VoxelFollowState::Synced { seq: 1 }
    );
    assert_eq!(c.chunks().field().get(3, 3), Some(33));
    assert!(c.follow().stats().catchups_loaded >= 1);
    // More edits there, and in an untouched region.
    s.clients[0]
        .request(&[set(4, 4, 44), set(40, 4, 40)])
        .unwrap();
    s.settle();
    let c = &s.clients[late];
    assert_eq!(
        c.state([0, 0]).unwrap(),
        VoxelFollowState::Synced { seq: 2 }
    );
    assert_eq!(c.chunks().field().get(4, 4), Some(44));
    assert_eq!(c.chunks().field().get(40, 4), Some(40));
    assert_same(s.server.chunks(), c.chunks(), "the joiner");
}

#[test]
fn an_edit_of_a_region_not_synced_for_the_sender_is_refused() {
    let mut s = synced(2);
    s.clients[1].view = Some(far());
    s.run(300);
    let conn = s.conn(1).unwrap();
    assert!(!s.server.voxel().is_synced(conn, ID, [0, 0]));
    assert!(matches!(
        s.clients[1].request(&[set(5, 5, 5)]),
        Err(VoxelNetError::NotSynced)
    ));
    raw_request(&mut s, 1, ID, &[set(5, 5, 5)]);
    s.step();
    assert_eq!(
        refusals(&s),
        [(conn, RpcRejectReason::Invalid(NOT_RELEVANT), false)]
    );
}

#[test]
fn a_mismatched_base_or_chunk_size_is_refused_loudly() {
    let region = |chunks: u8| VoxelNetDesc {
        region_chunks: chunks,
        region_radius_m: RADIUS,
    };
    let cases: Vec<(&str, VoxelNetDesc, VoxelChunks)> = vec![
        ("base", desc(), chunks_with(2, CHUNK, true)),
        ("chunk size", region(2), chunks_with(1, 16, true)),
        ("region side", region(2), chunks_with(1, CHUNK, true)),
        ("texels", desc(), chunks_with(1, CHUNK, false)),
    ];
    for (what, desc, mine) in cases {
        let mut s = Session::new(0);
        let i = s.join_with(&builder(), desc, mine, None);
        s.connect_all();
        s.run(120);
        let c = &s.clients[i];
        for r in c.regions() {
            assert!(
                matches!(c.state(r), Err(VoxelNetError::Mismatch { field: ID, what: w }) if w == what),
                "{what}: {:?}",
                c.state(r)
            );
        }
        assert_eq!(c.follow().stats().mismatched, 1, "{what}: one error log");
        assert_eq!(c.follow().stats().applied, 0);
        assert!(
            matches!(
                s.clients[i].request(&[set(1, 1, 1)]),
                Err(VoxelNetError::Mismatch { .. })
            ),
            "{what}"
        );
    }
    // A region hash that disagrees after the fold matched refuses the whole field (R4).
    let mut s = synced(1);
    let e = s.server.voxel().region_entity(ID, [1, 1]).unwrap();
    let mut lie = *s.server.world.get::<NetVoxelRegion>(e).unwrap();
    lie.base_hash ^= 1;
    s.server.world.insert(e, lie).unwrap();
    s.run(30);
    for r in s.clients[0].regions() {
        assert!(matches!(
            s.clients[0].state(r),
            Err(VoxelNetError::Mismatch {
                what: "a region's base hash",
                ..
            })
        ));
    }
}

#[test]
fn the_field_fold_is_pinned() {
    let fields = fixture_fields();
    let geom = *fields.geometry(ID).unwrap();
    let hashes: Vec<u64> = (0..geom.region_count())
        .map(|i| fields.region_hash(ID, geom.coord(i)).unwrap())
        .collect();
    // An independent fold: FNV-1a 64 over the geometry, little-endian, then every region hash.
    let mut bytes = Vec::new();
    bytes.extend(FIELD[0].to_le_bytes());
    bytes.extend(FIELD[1].to_le_bytes());
    bytes.extend((CHUNK as u16).to_le_bytes());
    bytes.push(4);
    bytes.push(1);
    for h in &hashes {
        bytes.extend(h.to_le_bytes());
    }
    let fold = fields.fold(ID).unwrap();
    assert_eq!(fold, fnv(bytes));
    assert_eq!(fold, field_fold(96, 64, 8, 4, true, hashes.iter().copied()));
    assert_eq!(fold, 0x7f31_99f4_57b6_d6d0, "the fixture field's fold");
    assert_eq!(
        field_fold(1, 2, 3, 4, false, [5, 6]),
        0x9b44_3e07_b509_7fb2,
        "the fold of fixed inputs"
    );
    // Caps past the client's constants are clamped (R4).
    let mut s = synced(1);
    let d = s.server.voxel().descriptor_entity(ID).unwrap();
    let mut lie = *s.server.world.get::<NetVoxelField>(d).unwrap();
    lie.max_edits_per_request = u8::MAX;
    lie.max_edit_area = u32::MAX;
    lie.pixels_per_s = u32::MAX;
    s.server.world.insert(d, lie).unwrap();
    s.run(30);
    let px = |k: u32| set(k % 32, k / 32, 1);
    let over: Vec<VoxelEdit> = (0..=MAX_EDITS_PER_REQUEST).map(px).collect();
    assert!(matches!(
        s.clients[0].request(&over),
        Err(VoxelNetError::Refused(EDIT_COUNT))
    ));
    let wide = rect(0, 0, 32, 32, EditOp::Raise(1));
    s.clients[0].request(&[wide]).unwrap();
    assert!(geom.side * geom.side <= MAX_REGION_PIXELS);
}

#[test]
fn a_resync_flood_is_drained_and_counted() {
    let mut s = synced(1);
    let conn = s.conn(0).unwrap();
    let mut sent = 0u64;
    let mut rows = None;
    for _ in 0..600 {
        if s.clients[0]
            .core
            .send_rpc(VoxelResync {
                field: ID,
                region_x: 1,
                region_y: 1,
                have: 0,
            })
            .is_ok()
        {
            sent += 1;
        }
        s.step();
        let inbox = s.server.world.resource::<RpcInbox<VoxelResync>>().unwrap();
        assert!(inbox.is_empty(), "drained every tick");
        let now = s.server.voxel().connection_rows();
        assert!(rows.is_none_or(|r| now <= r), "no growth");
        rows = Some(now);
    }
    s.run(5);
    assert!((19..=22).contains(&sent), "2 a second for 10 s: {sent}");
    assert_eq!(s.server.voxel().stats().resyncs, sent);
    assert_eq!(s.server.voxel().stats().pages_sent, 0);
    assert_eq!(s.clients[0].follow().stats().pages_refused, 0);
    let id = s.server.registry.rpc_id::<VoxelResync>().unwrap();
    for (field, rx, reason) in [(9u8, 0u16, UNKNOWN_FIELD), (ID, 3, UNKNOWN_REGION)] {
        s.run(60);
        let rpc = VoxelResync {
            field,
            region_x: rx,
            region_y: 0,
            have: 0,
        };
        let frame = rpc_message(s.tick + 1, id, |w| rpc.encode(w).unwrap());
        raw_send(&mut s, 0, &frame);
        s.step();
        assert_eq!(
            refusals(&s),
            [(conn, RpcRejectReason::Invalid(reason), false)]
        );
    }
}

#[test]
fn a_gap_warns_once_per_region() {
    let mut s = synced(1);
    // Without resyncs, so the gapped regions stay `Unsynced` (VOX-08e would catch them up).
    s.resyncs = false;
    s.server.voxel_mut().force_seq(ID, [0, 0], 5);
    s.server.voxel_mut().force_seq(ID, [1, 0], 9);
    // The client does not know of the gap before the first batch lands, so it sends raw.
    for k in 0..4 {
        raw_request(
            &mut s,
            0,
            ID,
            &[set(2, 2, 10 + k), set(40, 2, 10 + k), set(70, 2, 1)],
        );
        s.run(20);
    }
    s.settle();
    let c = &s.clients[0];
    assert_eq!(c.state([0, 0]).unwrap(), VoxelFollowState::Unsynced);
    assert_eq!(c.state([1, 0]).unwrap(), VoxelFollowState::Unsynced);
    assert_eq!(
        c.state([2, 0]).unwrap(),
        VoxelFollowState::Synced { seq: 4 }
    );
    let f = c.follow().stats();
    assert_eq!(f.gaps, 2, "one gap, so one warning, a region");
    assert_eq!(f.dropped, 6, "the rest are not followed");
}

#[test]
fn field_registration_refuses_a_region_past_its_cap() {
    let mut b = ReplicationRegistry::builder();
    for (chunks, radius) in [(0, 40.0), (33, 40.0), (4, 0.0), (4, f32::NAN)] {
        let d = VoxelNetDesc {
            region_chunks: chunks,
            region_radius_m: radius,
        };
        assert!(
            register_voxel_replication(&mut b, &d, euc_voxel_net::AllowAll).is_err(),
            "{chunks} chunks, {radius} m"
        );
    }
    // (32 × 16)² = 262,144 pixels a region, past `MAX_REGION_PIXELS` (M2).
    let big = VoxelNetDesc {
        region_chunks: 32,
        region_radius_m: 1_000.0,
    };
    let wide = VoxelChunks::new(euc_voxel_data::HeightField::new(512, 512), 16).unwrap();
    assert!(FieldGeometry::of(&wide, 32).is_err());
    let mut fields = VoxelNetFields::new();
    assert!(fields.insert(&big, net_field(), wide).is_err());
    // 16 × 16 at 16 a chunk: 65,536 pixels, the cap itself, passes.
    let at_cap = VoxelChunks::new(euc_voxel_data::HeightField::new(256, 256), 16).unwrap();
    let d = VoxelNetDesc {
        region_chunks: 16,
        region_radius_m: 182.0,
    };
    fields.insert(&d, net_field(), at_cap.clone()).unwrap();
    // A radius under the half-diagonal (256 × √½ = 181.02 m) is refused (V17).
    let under = VoxelNetDesc {
        region_chunks: 16,
        region_radius_m: 181.0,
    };
    assert!(VoxelNetFields::new()
        .insert(&under, net_field(), at_cap.clone())
        .is_err());
    let coarse = VoxelNetField {
        voxel_size: 0.5,
        ..net_field()
    };
    VoxelNetFields::new()
        .insert(&under, coarse, at_cap)
        .unwrap();
    // A duplicate id, and a server field whose chunks already hold edits.
    assert!(fields.insert(&desc(), net_field(), chunks()).is_err());
    let mut s = Session::new(0);
    let mut edited = chunks();
    edited.apply(&set(1, 1, 1));
    let other = VoxelNetField {
        id: 8,
        ..net_field()
    };
    assert!(euc_voxel_net::VoxelNetServer::add_field(&mut s.server.world, other, edited).is_err());
    euc_voxel_net::VoxelNetServer::add_field(&mut s.server.world, other, chunks()).unwrap();
}

// Replays.

/// A file the recorder fills.
#[derive(Clone, Default)]
struct File(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for File {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn replay_desc() -> ReplayDesc {
    let mut d = ReplayDesc::new(0x08d);
    d.chunk_ticks = Some(120);
    d
}

/// A session recorded from its first tick: two rounds of edits in regions (0, 0) and (1, 0),
/// the last at tick 400; the file and the session.
fn recorded() -> (Vec<u8>, Session) {
    let mut s = Session::new(1);
    let file = File::default();
    s.server
        .core
        .start_replay(replay_desc(), Box::new(file.clone()))
        .unwrap();
    s.sync_all(300);
    while s.tick < 200 {
        s.step();
    }
    s.clients[0]
        .request(&[set(2, 2, 20), set(40, 2, 21)])
        .unwrap();
    while s.tick < 400 {
        s.step();
    }
    s.clients[0].request(&[set(3, 3, 30)]).unwrap();
    while s.tick < 600 {
        s.step();
    }
    s.server.core.finish_replay().unwrap().unwrap();
    let bytes = file.0.lock().unwrap().clone();
    (bytes, s)
}

/// A playback client following the fixture field.
fn player(s: &Session) -> (ReplicationClient, World) {
    let (mut world, registry) = registry_world(&s.setup.builder);
    let mut fields = VoxelNetFields::new();
    fields.insert(&desc(), net_field(), chunks()).unwrap();
    world.insert_resource(fields);
    install_voxel_follow(&mut world, desc());
    let channels = ReplicationChannels::from_layout(&layout()).unwrap();
    (
        ReplicationClient::new(Arc::clone(&registry), channels),
        world,
    )
}

fn player_chunks(world: &World) -> &VoxelChunks {
    world
        .resource::<VoxelNetFields>()
        .unwrap()
        .chunks(ID)
        .unwrap()
}

#[test]
fn the_batch_records_without_a_replay_listing() {
    let mut s = synced(1);
    let d = ReplayDesc::new(1);
    assert!(d.exclude.is_empty() && d.public.is_empty());
    s.server
        .core
        .start_replay(d, Box::new(File::default()))
        .unwrap();
    s.clients[0].request(&[set(1, 1, 1)]).unwrap();
    s.settle();
    s.server.core.finish_replay().unwrap().unwrap();
}

#[test]
fn a_replay_from_the_start_converges() {
    let (bytes, s) = recorded();
    let (mut client, mut world) = player(&s);
    let registry = Arc::clone(&s.server.registry);
    let mut reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    while reader.step_into(&mut client, &mut world, 1).unwrap() == 1 {
        world.run_schedule();
    }
    assert_same(s.server.chunks(), player_chunks(&world), "the replay");
    let regions = s.clients[0].regions();
    for r in regions {
        assert!(matches!(
            euc_voxel_net::follow_state(&world, ID, r).unwrap(),
            VoxelFollowState::Synced { .. }
        ));
    }
}

/// A session recorded from its first tick with the voxel keyframe source: edits at ticks 200
/// and 400, and one that lands in the keyframe tick `first + 360` (R7). The file, the session,
/// the server's field after each tick from the sync on, and that keyframe tick.
fn recorded_hooked() -> (Vec<u8>, Session, BTreeMap<u64, VoxelChunks>, u64) {
    let mut s = Session::new(1);
    add_voxel_keyframe_source(&mut s.server.core).unwrap();
    let file = File::default();
    s.server
        .core
        .start_replay(replay_desc(), Box::new(file.clone()))
        .unwrap();
    let first = s.tick + 1;
    let edit_at = first + 360;
    s.sync_all(300);
    let mut fields = BTreeMap::new();
    fn step(s: &mut Session, fields: &mut BTreeMap<u64, VoxelChunks>) {
        s.step();
        fields.insert(s.tick, s.server.chunks().clone());
    }
    while s.tick < 200 {
        step(&mut s, &mut fields);
    }
    s.clients[0]
        .request(&[set(2, 2, 20), set(40, 2, 21)])
        .unwrap();
    while s.tick + 1 < edit_at {
        step(&mut s, &mut fields);
    }
    s.clients[0].request(&[set(4, 4, 50)]).unwrap();
    step(&mut s, &mut fields);
    assert_ne!(
        fields[&edit_at],
        fields[&(edit_at - 1)],
        "the edit lands in the keyframe tick"
    );
    while s.tick < 400 {
        step(&mut s, &mut fields);
    }
    s.clients[0].request(&[set(3, 3, 30)]).unwrap();
    while s.tick < 600 {
        step(&mut s, &mut fields);
    }
    s.server.core.finish_replay().unwrap().unwrap();
    let bytes = file.0.lock().unwrap().clone();
    (bytes, s, fields, edit_at)
}

#[test]
fn a_seek_shows_the_field_as_it_was_at_the_tick_sought() {
    let (bytes, s, fields, edit_at) = recorded_hooked();
    let registry = Arc::clone(&s.server.registry);
    let (mut client, mut world) = player(&s);
    add_voxel_keyframe_sink(&mut client).unwrap();
    let mut reader =
        ReplayReader::open(ReplaySource::Bytes(bytes.clone().into()), &registry).unwrap();
    let keyframes: Vec<u64> = reader.keyframes().collect();
    assert!(keyframes.contains(&edit_at), "{keyframes:?}");
    let first = reader.first_tick().unwrap();
    let last_key = *keyframes.last().unwrap();
    let check = |world: &World, tick: u64, when: &str| {
        assert_same(&fields[&tick], player_chunks(world), when);
        for r in [[0, 0], [1, 0], [2, 0]] {
            assert!(
                matches!(
                    euc_voxel_net::follow_state(world, ID, r).unwrap(),
                    VoxelFollowState::Synced { .. }
                ),
                "{when}: region {r:?}"
            );
        }
    };
    // Forward, back, forward; either side of the edited keyframe and in it; after the last
    // keyframe; and in a chunk before any edit.
    let ticks = [
        first + 500,
        first + 250,
        first + 550,
        edit_at,
        edit_at - 1,
        edit_at + 1,
        last_key + 5,
        210,
    ];
    for tick in ticks {
        assert_eq!(reader.seek(&mut client, &mut world, tick).unwrap(), tick);
        let report = reader.seek_report();
        assert!(report.keyframe_records >= 1, "seek to {tick}: {report:?}");
        assert!(report.keyframe_unhandled.is_empty(), "seek to {tick}");
        world.run_schedule();
        check(&world, tick, &format!("seek to {tick}"));
        for k in 1..=3 {
            assert_eq!(reader.step_into(&mut client, &mut world, 1).unwrap(), 1);
            world.run_schedule();
            check(&world, tick + k, &format!("{k} after seek to {tick}"));
        }
    }
    let seeded = world
        .resource::<euc_voxel_net::VoxelFollow>()
        .unwrap()
        .stats()
        .seeds_loaded;
    assert!(seeded >= 1, "{seeded}");

    // A seek ends where sequential play from the first tick does.
    let (mut client, mut world) = player(&s);
    add_voxel_keyframe_sink(&mut client).unwrap();
    let mut reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    while reader.step_into(&mut client, &mut world, 1).unwrap() == 1 {
        world.run_schedule();
        let tick = reader.tick().unwrap();
        if tick >= 220
            && let Some(field) = fields.get(&tick)
        {
            assert_same(field, player_chunks(&world), &format!("playing {tick}"));
        }
    }
    assert_same(s.server.chunks(), player_chunks(&world), "the end");
}

/// R7: the same session recorded twice gives the same version 2 file, byte for byte.
#[test]
fn a_hooked_recording_is_the_same_bytes_twice() {
    let (a, s, _, _) = recorded_hooked();
    let (b, _, _, _) = recorded_hooked();
    assert!(
        a == b,
        "two recordings differ ({} and {} bytes)",
        a.len(),
        b.len()
    );
    let registry = Arc::clone(&s.server.registry);
    let reader = ReplayReader::open(ReplaySource::Bytes(a.into()), &registry).unwrap();
    let h = reader.header();
    assert_eq!(h.format_version(), 2);
    assert_eq!(
        h.keyframe_sources,
        [(
            keyframe_hook_id(VOXEL_KEYFRAME_SOURCE),
            VOXEL_KEYFRAME_SOURCE.to_string()
        )]
    );
}

#[test]
fn a_seek_with_no_voxel_sink_shows_the_base_not_stale_state() {
    let (bytes, s, _, _) = recorded_hooked();
    let (mut client, mut world) = player(&s);
    let registry = Arc::clone(&s.server.registry);
    let mut reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    let base = chunks();
    let check = |world: &World, when: &str| {
        let state = |r| euc_voxel_net::follow_state(world, ID, r).unwrap();
        assert_eq!(state([0, 0]), VoxelFollowState::Unsynced, "{when}");
        assert_eq!(state([1, 0]), VoxelFollowState::Unsynced, "{when}");
        assert_eq!(state([2, 0]), VoxelFollowState::Synced { seq: 0 }, "{when}");
        assert!(same_field(player_chunks(world), &base), "{when}: the base");
    };
    // Play to the end, then seek forward from tick 0 and back.
    while reader.step_into(&mut client, &mut world, 1).unwrap() == 1 {
        world.run_schedule();
    }
    assert!(!same_field(player_chunks(&world), &base));
    let first = reader.first_tick().unwrap();
    let id = keyframe_hook_id(VOXEL_KEYFRAME_SOURCE);
    for tick in [first + 500, first + 300, first + 550] {
        reader.seek(&mut client, &mut world, tick).unwrap();
        let skipped = &reader.seek_report().keyframe_unhandled;
        assert!(
            matches!(skipped[..], [(i, n)] if i == id && n >= 1),
            "{skipped:?}"
        );
        world.run_schedule();
        check(&world, &format!("seek to {tick}"));
        reader.step_into(&mut client, &mut world, 3).unwrap();
        world.run_schedule();
        check(&world, &format!("after seek to {tick}"));
    }

    // A reconnect: the server's descriptor may come back under the same `NetEntity`, and the
    // follow still resets, keyed on the proxy's `Entity` (R9).
    let mut s = synced(1);
    s.clients[0].request(&[set(2, 2, 77)]).unwrap();
    s.settle();
    assert_eq!(s.clients[0].chunks().field().get(2, 2), Some(77));
    let before = s.clients[0].follow().descriptor(ID).unwrap();
    s.reconnect(0);
    s.connect_all();
    s.sync_all(600);
    let c = &s.clients[0];
    let after = c.follow().descriptor(ID).unwrap();
    assert_ne!(before, after, "a new proxy");
    // The follow went back to its base: the catch-up at seq 1 loaded, where a kept `Synced { 1 }`
    // would have dropped its page (R8).
    let f = c.follow().stats();
    assert!(f.catchups_loaded >= 1 && f.pages_dropped == 0, "{f:?}");
    assert_eq!(
        c.state([0, 0]).unwrap(),
        VoxelFollowState::Synced { seq: 1 }
    );
    assert_eq!(c.chunks().field().get(2, 2), Some(77));
    assert_eq!(
        c.state([1, 0]).unwrap(),
        VoxelFollowState::Synced { seq: 0 }
    );
}

// Rows and pins.

#[test]
fn stats_are_pruned_on_disconnect() {
    let mut s = synced(2);
    let gone = s.conn(1).unwrap();
    for by in 1..=4 {
        raw_request(&mut s, 1, ID, &four_squares(by));
    }
    s.step();
    s.clients[0].request(&[set(1, 1, 1)]).unwrap();
    s.step();
    assert_eq!(s.server.voxel().stats().rejected_for(gone, BUDGET), 1);
    let rows = s.server.voxel().connection_rows();
    let c = &mut s.clients[1];
    let id = c.endpoint.connections().next().unwrap().id();
    c.endpoint
        .disconnect(id, euc_transport::DisconnectReason::Closed);
    s.run(30);
    assert!(s.conn(1).is_none());
    let v = s.server.voxel();
    assert_eq!(v.stats().rejected_for(gone, BUDGET), 0);
    assert!(v.stats().rejected.keys().all(|(c, _)| *c != gone));
    assert_eq!(v.connection_backlog(gone), 0);
    assert!(
        v.connection_rows() < rows,
        "{} rows, {rows} before",
        v.connection_rows()
    );
    assert!(!v.is_synced(gone, ID, [0, 0]));
}

#[test]
fn a_middle_connection_is_pruned_and_the_others_kept() {
    // VOX-13: the prune merge-walks each map against the clients, so a gone connection between
    // two live ones goes and both neighbours keep every row.
    let mut s = synced(3);
    let conns: Vec<_> = (0..3).map(|i| s.conn(i).unwrap()).collect();
    for i in 0..3 {
        for by in 1..=4 {
            raw_request(&mut s, i, ID, &four_squares(by));
        }
    }
    s.step();
    for &c in &conns {
        assert_eq!(s.server.voxel().stats().rejected_for(c, BUDGET), 1);
    }
    let rows = s.server.voxel().connection_rows();
    let c = &mut s.clients[1];
    let id = c.endpoint.connections().next().unwrap().id();
    c.endpoint
        .disconnect(id, euc_transport::DisconnectReason::Closed);
    s.run(30);
    assert!(s.conn(1).is_none());
    let v = s.server.voxel();
    assert_eq!(v.stats().rejected_for(conns[1], BUDGET), 0);
    assert!(!v.is_synced(conns[1], ID, [0, 0]));
    for c in [conns[0], conns[2]] {
        assert_eq!(v.stats().rejected_for(c, BUDGET), 1, "{c:?} kept its row");
        assert!(v.is_synced(c, ID, [0, 0]), "{c:?} kept its synced set");
    }
    assert!(v.connection_rows() < rows);
    // The neighbours kept their pixel buckets too: three more requests, which a fresh bucket
    // would take whole (15,360 of 16,384), still meet the budget (#887 review N4).
    for i in [0, 2] {
        for by in 5..=7 {
            raw_request(&mut s, i, ID, &four_squares(by));
        }
    }
    s.step();
    let v = s.server.voxel();
    for c in [conns[0], conns[2]] {
        assert!(
            v.stats().rejected_for(c, BUDGET) >= 2,
            "{c:?} kept its bucket"
        );
    }
}

#[test]
fn the_voxel_types_pin_the_schema_hash() {
    let mut world = World::new(euc_ecs::WorldDesc::default());
    let empty = ReplicationRegistry::builder().finish(&mut world).unwrap();
    let mut b = ReplicationRegistry::builder();
    register_voxel_replication(&mut b, &desc(), euc_voxel_net::AllowAll).unwrap();
    let mut world = World::new(euc_ecs::WorldDesc::default());
    let voxel = b.finish(&mut world).unwrap();
    println!(
        "Hello hashes: without voxel schema {:#018x} classes {:#018x}; with voxel schema {:#018x} \
         classes {:#018x}",
        empty.schema_hash(),
        empty.class_table_hash(),
        voxel.schema_hash(),
        voxel.class_table_hash()
    );
    // The edit list and chunk-edit versions the wire carries (V7).
    assert_eq!(EDITS_VERSION, 2);
    assert_eq!(CHUNK_EDITS_VERSION, 1);
    // REPL-25's schema encoding 3 moved both, from 0xa4f8_275e_42db_e260 and
    // 0xc27f_e621_4cc8_e9b8.
    assert_eq!(
        voxel.schema_hash(),
        0xffea_3fdb_a270_b8a5,
        "schema_hash with the voxel types"
    );
    assert_eq!(
        voxel.class_table_hash(),
        0xbf68_284a_063b_d60b,
        "class_table_hash at a 40 m region radius"
    );
}

/// The first error client `i`'s receive reports, within a second.
fn first_error(s: &mut Session, i: usize) -> Option<String> {
    for _ in 0..60 {
        s.step();
        if let Err(e) = &s.clients[i].last {
            return Some(e.to_string());
        }
    }
    None
}

#[test]
fn a_client_without_the_voxel_registry_is_refused_at_hello() {
    let mut s = Session::new(0);
    let mut plain = ReplicationRegistry::builder();
    plain.register::<Mover>().unwrap();
    plain
        .register_class(euc_replication::NetClassDesc::new("pawn", 150.0))
        .unwrap();
    let i = s.join_with(&plain, desc(), chunks(), None);
    let err = first_error(&mut s, i);
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("schema mismatch")),
        "{err:?}"
    );
    assert!(s.server.core.clients().count() == 0 || s.clients[i].core.server_tick().is_none());
}

#[test]
fn a_client_with_another_region_radius_is_refused_at_hello() {
    let mut s = Session::new(0);
    let other = VoxelNetDesc {
        region_chunks: 4,
        region_radius_m: 50.0,
    };
    let i = s.join_with(
        &builder_with(&other, Recorder::default()),
        other,
        chunks(),
        None,
    );
    let err = first_error(&mut s, i);
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("class table mismatch")),
        "{err:?}"
    );
}

#[test]
fn the_edit_cap_matches_the_largest_edit() {
    assert_eq!(MAX_ONE_EDIT_BYTES, 22);
    assert_eq!(
        MAX_EDITS_PER_REQUEST as usize,
        (MAX_EDIT_BYTES - EDITS_HEADER_BYTES) / MAX_ONE_EDIT_BYTES
    );
    assert_eq!(MAX_EDITS_PER_REQUEST, 43);
    let largest = [
        rect(0, 0, 1, 1, EditOp::Paint([0; 4])),
        rect(0, 0, 1, 1, EditOp::Blend([0; 4])),
    ];
    for e in largest {
        assert_eq!(edit_len(&e), MAX_ONE_EDIT_BYTES);
        assert_eq!(
            encode_edits(&[e]).len(),
            EDITS_HEADER_BYTES + MAX_ONE_EDIT_BYTES
        );
    }
    let full = vec![largest[0]; MAX_EDITS_PER_REQUEST as usize];
    assert!(encode_edits(&full).len() <= MAX_EDIT_BYTES);
    // The setting's range ends at the cap.
    let settings =
        include_str!("../../../../../docs/game-engine/modules/rendering/voxel.settings.ron");
    let row = settings
        .split("key: \"voxel.net_max_edits_per_request\"")
        .nth(1)
        .expect("the setting is declared");
    let kind = row.split("kind: ").nth(1).unwrap().lines().next().unwrap();
    assert_eq!(kind, "Int(min: 1, max: 43),");
    let mut p = VoxelNetParams::default();
    assert!(p.apply_setting(
        "voxel.net_max_edits_per_request",
        &euc_reflect::settings::SettingValue::Int(43)
    ));
    assert!(!p.apply_setting(
        "voxel.net_max_edits_per_request",
        &euc_reflect::settings::SettingValue::Int(44)
    ));
}

// VOX-12: the merge-walk sync pass against VOX-08d's pairwise rules.

/// What the sync pass should hold, from VOX-08d's rules asked pair by pair through
/// `multicast_reaches`: a region reached, unsynced and never edited becomes synced; one synced
/// and no longer reached is unsynced. Keyed by (connection, field, region).
/// Per pair: whether the server holds it synced, and whether it waits for a catch-up (VOX-08e),
/// whose completion the model takes from the server.
type Model = std::collections::BTreeMap<(ConnectionId, u8, [u16; 2]), (bool, bool)>;

fn model_pass(model: &mut Model, core: &euc_replication::ReplicationServer, world: &mut World) {
    let clients: Vec<ConnectionId> = core.clients().collect();
    model.retain(|(c, _, _), _| clients.contains(c));
    let mut q = world.query::<(euc_ecs::Entity, &NetVoxelRegion)>();
    let regions: Vec<(Option<euc_replication::NetEntity>, u8, [u16; 2], bool)> = q
        .iter(world)
        .map(|(e, r)| {
            (
                core.net_entity(e),
                r.field,
                [r.region_x, r.region_y],
                r.edited,
            )
        })
        .collect();
    for &conn in &clients {
        for &(net, field, coord, edited) in &regions {
            let reached = net.is_some_and(|n| core.multicast_reaches(conn, n));
            let (synced, pending) = model.entry((conn, field, coord)).or_insert((false, false));
            if reached && !*synced {
                if edited {
                    *pending = true;
                } else {
                    *synced = true;
                }
            } else if !reached {
                *synced = false;
                *pending = false;
            }
        }
    }
}

/// A seeded session over two fields of 96 regions each, the second added after other entities,
/// so every client's reached list interleaves regions with pawns: views that move, a client
/// that joins and one that reconnects, pawns spawned and despawned, a held `Spawn` and a held
/// `Despawn`, and edits. After every send the server's synced sets equal the pairwise model's.
#[test]
fn the_sync_pass_matches_the_pairwise_model_after_every_send() {
    let desc = VoxelNetDesc {
        region_chunks: 1,
        region_radius_m: 6.0,
    };
    let builder = builder_with(&desc, Recorder::default());
    let setup = Setup {
        desc,
        builder: builder.clone(),
        ..Setup::default()
    };
    let mut s = Session::with(4, setup);
    s.connect_all();
    let pawn = s.server.registry.class("pawn").unwrap();
    let mut rng = Rng(0x5eed_0012);
    let mut pawns: Vec<euc_ecs::Entity> = Vec::new();
    let spawn_pawn = |s: &mut Session, rng: &mut Rng| {
        let w = &mut s.server.world;
        let e = w.spawn();
        w.insert(
            e,
            NetReplicate {
                class: pawn,
                template: None,
            },
        )
        .unwrap();
        let (x, y) = (f64::from(rng.below(96)), f64::from(rng.below(140)));
        w.insert(e, NetOrigin(view_at(x, y).position)).unwrap();
        e
    };
    for _ in 0..12 {
        let e = spawn_pawn(&mut s, &mut rng);
        pawns.push(e);
    }
    s.step();
    // The second field, 72 m along y, gets its nets after the pawns.
    let second = VoxelNetField {
        id: ID + 1,
        origin: view_at(0.0, 72.0).position,
        voxel_size: 1.0,
    };
    VoxelNetServer::add_field(&mut s.server.world, second, chunks()).unwrap();
    for _ in 0..12 {
        let e = spawn_pawn(&mut s, &mut rng);
        pawns.push(e);
    }

    let mut model = Model::new();
    let (mut completed_before, mut caught_up_total) = (0, 0);
    let (mut checked, mut reached_mixed, mut synced_seen, mut unsynced_after) = (0, 0, 0, 0);
    let mut was_synced = std::collections::BTreeSet::new();
    for t in 0..900u32 {
        // Views move every 20 ticks; one client in four looks away from both fields.
        if t % 20 == 0 {
            for c in &mut s.clients {
                c.view = Some(if rng.below(4) == 0 {
                    far()
                } else {
                    view_at(f64::from(rng.below(96)), f64::from(rng.below(140)))
                });
            }
        }
        match t {
            100 => {
                s.join();
            }
            200 => s.reconnect(1),
            300 => {
                let conn = s.conn(0).unwrap();
                faults::inject(conn, FaultKind::Spawn, SendFault::Blocked, 1_000);
            }
            340 => faults::clear(),
            400 => {
                let conn = s.conn(2).unwrap();
                faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000);
            }
            480 => faults::clear(),
            _ => {}
        }
        if t % 15 == 0 && !pawns.is_empty() {
            let gone = pawns.swap_remove(rng.below(pawns.len() as u64) as usize);
            s.server.world.despawn(gone).unwrap();
            let e = spawn_pawn(&mut s, &mut rng);
            pawns.push(e);
        }
        if t % 9 == 0 {
            let i = rng.below(s.clients.len() as u64) as usize;
            let (x, y) = (rng.below(96), rng.below(64));
            let _ = s.clients[i].request(&[set(x, y, 1 + rng.below(8) as u16)]);
        }
        s.step_with(|core, world| {
            model_pass(&mut model, core, world);
            let mut q = world.query::<(euc_ecs::Entity, &NetVoxelRegion)>();
            let region_nets: std::collections::BTreeSet<_> = q
                .iter(world)
                .filter_map(|(e, _)| core.net_entity(e))
                .collect();
            for conn in core.clients() {
                // Whether a pawn sits between two regions in what this client is reached by.
                let kinds: Vec<bool> = core
                    .multicast_reached(conn)
                    .unwrap()
                    .map(|n| region_nets.contains(&n))
                    .collect();
                let first = kinds.iter().position(|&r| r);
                let last = kinds.iter().rposition(|&r| r);
                if let (Some(a), Some(b)) = (first, last) {
                    reached_mixed += usize::from(kinds[a..b].iter().any(|&r| !r));
                }
            }
        });
        let completed = s.server.voxel().stats().catchups_completed;
        let mut caught_up = 0;
        for (&(conn, field, coord), entry) in &mut model {
            let have = s.server.voxel().is_synced(conn, field, coord);
            if entry.1 && !entry.0 {
                // A catch-up candidate: synced once its catch-up completes.
                if have {
                    *entry = (true, false);
                    caught_up += 1;
                }
            } else {
                assert_eq!(
                    have, entry.0,
                    "tick {t}: {conn:?} field {field} region {coord:?}"
                );
            }
            checked += 1;
            if have {
                synced_seen += 1;
                was_synced.insert((conn, field, coord));
            } else if was_synced.contains(&(conn, field, coord)) {
                unsynced_after += 1;
            }
        }
        // Each pair the model took from the server is one catch-up completed in this send.
        assert!(
            caught_up <= completed - completed_before,
            "tick {t}: {caught_up} pairs synced by {} catch-ups",
            completed - completed_before
        );
        completed_before = completed;
        caught_up_total += caught_up;
    }
    assert!(checked > 100_000, "{checked} pairs checked");
    assert!(caught_up_total > 0, "no catch-up completed");
    assert!(synced_seen > 0 && unsynced_after > 0);
    assert!(
        reached_mixed > 0,
        "no reached list had a pawn between two regions"
    );
    assert!(
        model.keys().any(|&(_, f, _)| f == ID + 1),
        "the second field was modelled"
    );
}

// The sync pass's cost (R9): printed for the module spec's CPU row, not asserted.

#[test]
// Wall time is what this test reports; it asserts nothing on it, so determinism is untouched.
#[allow(clippy::disallowed_methods)]
fn the_sync_pass_cost_at_64_clients_and_1024_regions() {
    // 256 × 256 pixels in regions of one 8-pixel chunk: 32 × 32 = 1,024 regions.
    let desc = VoxelNetDesc {
        region_chunks: 1,
        region_radius_m: 6.0,
    };
    let big = || {
        let mut c = VoxelChunks::new(euc_voxel_data::HeightField::new(256, 256), 8).unwrap();
        c.clear_dirty();
        c
    };
    let builder = builder_with(&desc, Recorder::default());
    let setup = Setup {
        desc,
        builder: builder.clone(),
        chunks: big,
        ..Setup::default()
    };
    let mut s = Session::with(0, setup);
    for _ in 0..64 {
        s.join_with(&builder, desc, big(), None);
    }
    let t = Instant::now();
    let mut steps = 0;
    while !(s.clients.iter().all(|c| c.core.server_tick().is_some())
        && s.server.core.clients().count() == 64)
    {
        s.step();
        steps += 1;
        assert!(
            steps < 3_000,
            "{} of 64 connected",
            s.server.core.clients().count()
        );
    }
    s.run(120);
    println!("64 clients connected in {steps} steps, {:?}", t.elapsed());
    let mut best = f64::MAX;
    for _ in 0..20 {
        s.flush = false;
        s.step();
        let t = Instant::now();
        let tick = s.tick + 1;
        euc_voxel_net::flush_voxel_server(&mut s.server.core, &mut s.server.world, tick);
        best = best.min(t.elapsed().as_secs_f64() * 1e3);
    }
    println!("R9: the voxel flush (sync pass) at 64 clients × 1,024 regions: {best:.3} ms a send");
}
