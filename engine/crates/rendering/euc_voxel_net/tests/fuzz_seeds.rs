//! The voxel seeds of three fuzz targets in `engine/fuzz`, from the fixture in
//! `common/fixture.rs`, which the fuzz crate compiles by path:
//! - `client_rpc` (VOX-08d): one message of each server-to-client voxel RPC, decoded with the
//!   voxel registry;
//! - `server_rpc` (VOX-08e, G6): one message of each client-to-server voxel RPC, through the
//!   receive and then the voxel server's drain and resync handler;
//! - `voxel_page_assembly` (VOX-08e, E11): operation sequences for a client's follow;
//! - `voxel_replay_file` (VOX-16): a version 2 replay of a voxel server with the voxel keyframe
//!   source, played with seeks through the voxel sink.
//!
//! An RPC seed's first byte is the target's flags: bit 0 says the message came on the events
//! channel, bit 1 picks the voxel registry. Each seed is checked against the entry the target
//! calls, and the checked-in files must match what this file writes today. `EUC_FUZZ_BLESS=1`
//! rewrites them; a plain run never writes into the repository.

mod common;

use common::fixture;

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

/// The writer a recording goes into.
#[derive(Clone, Default)]
struct File(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for File {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// VOX-16: the `voxel_replay_file` seed, a version 2 recording of a voxel server with the voxel
/// keyframe source, chunks of 60 ticks and edits before the second and third keyframes, run
/// through the target's entry with the voxel sink: it plays whole and its field converges.
#[test]
fn the_voxel_replay_file_seeds_are_current() {
    let mut s = common::Session::new(1);
    euc_voxel_net::add_voxel_keyframe_source(&mut s.server.core).unwrap();
    let file = File::default();
    let mut desc = euc_replication::ReplayDesc::new(0x16);
    desc.chunk_ticks = Some(60);
    s.server
        .core
        .start_replay(desc, Box::new(file.clone()))
        .unwrap();
    s.sync_all(300);
    let first = s.tick;
    while s.tick < first + 50 {
        s.step();
    }
    s.clients[0]
        .request(&[common::set(2, 2, 20), common::set(40, 2, 21)])
        .unwrap();
    while s.tick < first + 110 {
        s.step();
    }
    s.clients[0].request(&[common::set(70, 40, 9)]).unwrap();
    while s.tick < first + 150 {
        s.step();
    }
    s.server.core.finish_replay().unwrap().unwrap();
    let bytes = file.0.lock().unwrap().clone();
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 2, "version 2");

    let (mut world, registry) = fixture::voxel_replay_replication();
    let channels = euc_replication::ReplicationChannels::from_layout(&common::layout()).unwrap();
    let played = fuzz::replay_file_seeking(
        &registry,
        channels,
        &mut world,
        &bytes,
        euc_voxel_net::add_voxel_keyframe_sink,
        euc_ecs::World::run_schedule,
    )
    .unwrap();
    assert!(played > 0);
    let player = world
        .resource::<euc_voxel_net::VoxelNetFields>()
        .unwrap()
        .chunks(fixture::ID)
        .unwrap();
    let server = s.server.chunks();
    for c in server.chunks() {
        assert_eq!(server.chunk_bytes(c), player.chunk_bytes(c), "chunk {c:?}");
    }
    check_seeds("voxel_replay_file", &[("recorded", bytes)]);
}
