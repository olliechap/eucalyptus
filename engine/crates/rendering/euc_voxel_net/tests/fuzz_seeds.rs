//! The voxel seeds of three fuzz targets in `engine/fuzz`, from the fixture in
//! `common/fixture.rs`, which the fuzz crate compiles by path:
//! - `client_rpc` (VOX-08d): one message of each server-to-client voxel RPC, decoded with the
//!   voxel registry;
//! - `server_rpc` (VOX-08e, G6): one message of each client-to-server voxel RPC, through the
//!   receive and then the voxel server's drain and resync handler;
//! - `voxel_page_assembly` (VOX-08e, E11): operation sequences for a client's follow;
//! - `voxel_replay_keyframes` (VOX-16): replay files of format version 2 with the voxel
//!   keyframe source, one recorded and two crafted (empty pages, short pages), played and
//!   sought with the voxel keyframe sink.
//!
//! An RPC seed's first byte is the target's flags: bit 0 says the message came on the events
//! channel, bit 1 picks the voxel registry. Each seed is checked against the entry the target
//! calls, and the checked-in files must match what this file writes today. `EUC_FUZZ_BLESS=1`
//! rewrites them; a plain run never writes into the repository.

mod common;

use common as fixture;

use std::path::{Path, PathBuf};

use euc_replication::{fuzz, NetEntity, ReplicationRegistry, Rpc};
use euc_transport::{BitWriter, NetCodec};
use euc_voxel_data::{EditOp, EditShape, VoxelEdit};
use euc_voxel_net::{
    NetEdits, NetPage, VoxelEditBatch, VoxelEditRequest, VoxelNetServer, VoxelRegionPage,
    VoxelResync,
};

const ON_EVENTS: u8 = 1;
/// The flag that picks the voxel registry in the `client_rpc` target.
const VOXEL: u8 = 2;

fn seed_dir(target: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fuzz/seeds")
        .join(target)
}

/// Checks (or, under `EUC_FUZZ_BLESS`, writes) one target's seeds.
fn check_seeds(target: &str, seeds: &[(&str, Vec<u8>)]) {
    let dir = seed_dir(target);
    let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
    for (name, bytes) in seeds {
        let path = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        let on_disk = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("{}: {err}; run with EUC_FUZZ_BLESS=1", path.display()));
        assert!(
            on_disk == *bytes,
            "{} is stale; run with EUC_FUZZ_BLESS=1",
            path.display()
        );
    }
}

fn id<R: Rpc>(registry: &ReplicationRegistry) -> u16 {
    registry.rpc_id::<R>().unwrap()
}

/// A server RPC message: the kind (8), the tick, the id, the entity it is about, the payload.
fn rpc_message(tick: u64, id: u16, about: Option<NetEntity>, rpc: &impl NetCodec) -> Vec<u8> {
    let mut buf = vec![0u8; 2_048];
    let mut w = BitWriter::new(&mut buf);
    w.write_bits(8, 8).unwrap();
    w.write_bits(tick, 64).unwrap();
    w.write_bits(u64::from(id), 16).unwrap();
    if let Some(n) = about {
        w.write_bits(u64::from(n.to_bits()), 32).unwrap();
    }
    rpc.encode(&mut w).unwrap();
    let n = w.finish();
    buf.truncate(n);
    buf
}

fn with_flags(flags: u8, message: Vec<u8>) -> Vec<u8> {
    let mut out = vec![flags];
    out.extend(message);
    out
}

#[test]
fn the_client_rpc_voxel_seeds_are_current() {
    let (mut world, registry) = fixture::voxel_replication();
    let edits = NetEdits(vec![
        VoxelEdit::set(3, 4, Some(9)),
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [40, 20],
                radius: 3,
            },
            op: EditOp::Blend([20, 16, 12, 160]),
        },
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [30, 30, 4, 4],
            },
            op: EditOp::Raise(-2),
        },
    ]);
    let about = Some(NetEntity::new(3, 0).unwrap());
    let seeds = vec![
        (
            "voxel_edit_batch",
            with_flags(
                ON_EVENTS | VOXEL,
                rpc_message(
                    12,
                    id::<VoxelEditBatch>(&registry),
                    about,
                    &VoxelEditBatch {
                        field: fixture::ID,
                        region_x: 1,
                        region_y: 0,
                        seq: 7,
                        edits,
                    },
                ),
            ),
        ),
        (
            "voxel_region_page",
            with_flags(
                ON_EVENTS | VOXEL,
                rpc_message(
                    13,
                    id::<VoxelRegionPage>(&registry),
                    None,
                    &VoxelRegionPage {
                        field: fixture::ID,
                        region_x: 2,
                        region_y: 1,
                        seq: 7,
                        page: 0,
                        pages: 2,
                        bytes: NetPage((0..200u8).collect()),
                    },
                ),
            ),
        ),
    ];
    for (name, s) in &seeds {
        assert!(s[0] & VOXEL != 0, "{name}");
        // Each decodes; the batch is about an entity a fresh client does not hold.
        let _ = fuzz::client_rpc(&registry, &mut world, s[0] & ON_EVENTS != 0, &s[1..]);
    }
    assert!(fuzz::client_rpc(&registry, &mut world, true, &seeds[1].1[1..]).is_ok());
    check_seeds("client_rpc", &seeds);
}

/// VOX-08e (G6): the server's receive of each client-to-server voxel RPC, then its drain: the
/// request is accepted and applied, and the resync of a synced region is honoured.
#[test]
fn the_server_rpc_voxel_seeds_are_current() {
    let (mut world, registry) = fixture::voxel_server_replication();
    let seeds = vec![
        (
            "voxel_edit_request",
            with_flags(
                ON_EVENTS | VOXEL,
                rpc_message(
                    5,
                    id::<VoxelEditRequest>(&registry),
                    None,
                    &VoxelEditRequest {
                        field: fixture::ID,
                        edits: NetEdits(vec![
                            VoxelEdit::set(3, 4, Some(9)),
                            VoxelEdit {
                                shape: EditShape::Rect {
                                    rect: [30, 30, 4, 4],
                                },
                                op: EditOp::Raise(2),
                            },
                        ]),
                    },
                ),
            ),
        ),
        (
            "voxel_resync",
            with_flags(
                ON_EVENTS | VOXEL,
                rpc_message(
                    6,
                    id::<VoxelResync>(&registry),
                    None,
                    &VoxelResync {
                        field: fixture::ID,
                        region_x: 1,
                        region_y: 0,
                        have: 0,
                    },
                ),
            ),
        ),
    ];
    for (name, s) in &seeds {
        assert!(s[0] & VOXEL != 0, "{name}");
        let outcome =
            fixture::voxel_server_rpc(&registry, &mut world, s[0] & ON_EVENTS != 0, &s[1..]);
        assert!(outcome.is_ok(), "{name}: {outcome:?}");
    }
    let stats = world.resource::<VoxelNetServer>().unwrap().stats();
    assert_eq!(stats.accepted, 1, "{stats:?}");
    assert_eq!((stats.resyncs, stats.resyncs_honoured), (1, 1), "{stats:?}");
    check_seeds("server_rpc", &seeds);
}

/// VOX-08e (E11): `voxel_page_assembly` inputs, each run through the target's entry.
#[test]
fn the_voxel_page_assembly_seeds_are_current() {
    let seeds: Vec<(&str, Vec<u8>)> = vec![
        // Three edits of region 0 whose batches are all lost, then its catch-up.
        (
            "a_catch_up",
            vec![
                1, 0, 3, 4, 9, 1, 1, 0, 5, 6, 7, 1, 1, 0, 8, 8, 8, 1, 2, 0, 255,
            ],
        ),
        // Region 1: seq 1 arrives, seq 2 is lost, seq 3 shows the gap; then its catch-up.
        (
            "a_gap_then_a_catch_up",
            vec![
                1, 1, 1, 1, 5, 0, 1, 1, 2, 2, 6, 1, 1, 1, 3, 3, 7, 0, 2, 1, 255,
            ],
        ),
        // Region 2 edited and lost, its proxy despawned and respawned edited, a catch-up, the
        // field reset, and the catch-up again.
        (
            "proxy_changes",
            vec![
                1, 2, 1, 1, 4, 1, 3, 2, 4, 2, 1, 2, 2, 255, 7, 0, 2, 2, 255, 6, 0,
            ],
        ),
        // Raw pages and a raw batch the follow must refuse or drop.
        (
            "raw_pages",
            vec![
                0, 0, 9, 0, 0, 2, 5, 1, 2, 3, 4, 5, 0, 0, 9, 0, 1, 2, 3, 9, 9, 9, 5, 0, 10, 0,
            ],
        ),
    ];
    let runs: Vec<_> = seeds
        .iter()
        .map(|(_, s)| fixture::page_assembly(s))
        .collect();
    for ((name, _), run) in seeds.iter().zip(&runs).take(3) {
        assert!(run.checked >= 1, "{name}: {run:?}");
    }
    assert!(runs[3].refused >= 1, "{:?}", runs[3]);
    check_seeds("voxel_page_assembly", &seeds);
}

/// A replay file whose voxel keyframe source writes, at each keyframe, `records`.
fn crafted_replay(records: fn(&euc_ecs::World, u64, &mut euc_replication::KeyframeOut)) -> Vec<u8> {
    let mut s = common::Session::new(0);
    s.server
        .core
        .add_keyframe_source(euc_voxel_net::VOXEL_KEYFRAME_SOURCE, records)
        .unwrap();
    recorded(s, 0, 130)
}

/// Records `s` for `ticks`, with edits at tick `edit` when it has a client.
fn recorded(mut s: common::Session, edit: u64, ticks: u64) -> Vec<u8> {
    let file = ReplayFile::default();
    let mut desc = euc_replication::ReplayDesc::new(0x16);
    desc.chunk_ticks = Some(60);
    s.server
        .core
        .start_replay(desc, Box::new(file.clone()))
        .unwrap();
    let end = s.tick + ticks;
    while s.tick < end {
        if s.tick == edit && !s.clients.is_empty() {
            s.clients[0]
                .request(&[common::set(2, 2, 20), common::set(40, 2, 21)])
                .unwrap();
        }
        s.step();
    }
    s.server.core.finish_replay().unwrap().unwrap();
    file.0.lock().unwrap().clone()
}

#[derive(Clone, Default)]
struct ReplayFile(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for ReplayFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A page record as the voxel source lays it out: field 7, the region, seq 1, the page and the
/// page count, then `len` bytes.
fn page_record(region: u16, page: u16, pages: u16, len: usize) -> Vec<u8> {
    let mut r = vec![1u8, fixture::ID];
    r.extend_from_slice(&region.to_le_bytes());
    r.extend_from_slice(&0u16.to_le_bytes());
    r.extend_from_slice(&1u32.to_le_bytes());
    r.extend_from_slice(&page.to_le_bytes());
    r.extend_from_slice(&pages.to_le_bytes());
    r.resize(14 + len, 0);
    r
}

/// A keyframe's `begin`, then a thousand empty pages, each of a new region.
fn empty_pages(_: &euc_ecs::World, _: u64, out: &mut euc_replication::KeyframeOut) {
    out.push(&[0]);
    for region in 0..1_000 {
        out.push(&page_record(region, 0, 1, 0));
    }
}

/// A keyframe's `begin`, then first pages of two-page regions, each a byte short.
fn short_pages(_: &euc_ecs::World, _: u64, out: &mut euc_replication::KeyframeOut) {
    out.push(&[0]);
    let full = euc_replication::MAX_KEYFRAME_RECORD_BYTES - 14;
    for region in 0..4 {
        out.push(&page_record(region, 0, 2, full - 1));
    }
}

/// The voxel replay target's input through the entry it calls, with the voxel sink.
fn play_with_voxel_sink(bytes: &[u8]) -> Result<u64, euc_replication::ReplicationError> {
    let (mut world, registry) = fixture::voxel_replication();
    let channels = euc_replication::ReplicationChannels::from_layout(&common::layout()).unwrap();
    fuzz::replay_file_seeking(
        &registry,
        channels,
        &mut world,
        bytes,
        euc_voxel_net::add_voxel_keyframe_sink,
    )
}

/// VOX-16: the `voxel_replay_keyframes` seeds. A recording with the voxel keyframe source and
/// edits plays whole and seeks to each keyframe; the crafted files, a keyframe of empty pages
/// and one of short pages, are refused by the sink, naming it.
#[test]
fn the_voxel_replay_keyframe_seeds_are_current() {
    let mut s = common::Session::new(1);
    euc_voxel_net::add_voxel_keyframe_source(&mut s.server.core).unwrap();
    s.sync_all(300);
    let edit = s.tick + 10;
    let hooked = recorded(s, edit, 130);
    assert!(play_with_voxel_sink(&hooked).unwrap() >= 130);
    {
        // Its last keyframe, after the edits, seeds both edited regions.
        let (mut world, registry) = fixture::voxel_replication();
        let channels =
            euc_replication::ReplicationChannels::from_layout(&common::layout()).unwrap();
        let mut client = euc_replication::ReplicationClient::new(registry.clone(), channels);
        euc_voxel_net::add_voxel_keyframe_sink(&mut client).unwrap();
        let source = euc_replication::ReplaySource::Bytes(hooked.clone().into());
        let mut reader = euc_replication::ReplayReader::open(source, &registry).unwrap();
        let last = reader.keyframes().last().unwrap();
        reader.seek(&mut client, &mut world, last).unwrap();
        let seed = world.resource::<euc_voxel_net::ReplayRegionSeed>().unwrap();
        assert_eq!((seed.tick(), seed.regions()), (Some(last), 2));
    }

    let empty = crafted_replay(empty_pages);
    let short = crafted_replay(short_pages);
    for (what, bytes) in [("empty", &empty), ("short", &short)] {
        match play_with_voxel_sink(bytes) {
            Err(e) => assert!(
                e.to_string().contains(euc_voxel_net::VOXEL_KEYFRAME_SOURCE),
                "{what}: {e}"
            ),
            Ok(ticks) => panic!("{what} pages were read ({ticks} ticks)"),
        }
    }
    check_seeds(
        "voxel_replay_keyframes",
        &[
            ("recorded", hooked),
            ("empty_pages", empty),
            ("short_pages", short),
        ],
    );
}
